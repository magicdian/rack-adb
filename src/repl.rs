#![cfg_attr(not(windows), allow(dead_code))]

use std::fs;
use std::io::BufRead;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
#[cfg(windows)]
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, Result, bail};
use crossterm::cursor::MoveTo;
use crossterm::terminal::{Clear, ClearType};
use crossterm::ExecutableCommand;
use regex::RegexBuilder;
use crate::adb_shim::{has_explicit_target, rewrite_args_for_alias};

#[cfg(windows)]
use windows_sys::Win32::System::Console::{
    CTRL_BREAK_EVENT, CTRL_C_EVENT, SetConsoleCtrlHandler,
};

use crate::adb_exec::{ExecIoMode, ExecOutcome};
use crate::config::RadbConfig;
use crate::interactive_session::InteractiveSession;

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedPipeline {
    commands: Vec<ParsedCommand>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedCommand {
    argv: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LoopSignal {
    Continue,
    Exit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ExecStatus {
    code: i32,
    signal: LoopSignal,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Word(String),
    Pipe,
    AndAnd,
}

#[cfg(windows)]
static CTRL_C_INTERRUPTED: AtomicBool = AtomicBool::new(false);

#[cfg(windows)]
unsafe extern "system" fn repl_ctrl_handler(signal: u32) -> i32 {
    if signal == CTRL_C_EVENT || signal == CTRL_BREAK_EVENT {
        CTRL_C_INTERRUPTED.store(true, Ordering::SeqCst);
        return 1;
    }
    0
}

pub fn run_windows_repl(config: RadbConfig, initial_alias: Option<&str>) -> Result<()> {
    #[cfg(windows)]
    {
        return run_windows_repl_impl(config, initial_alias);
    }
    #[cfg(not(windows))]
    {
        let _ = (config, initial_alias);
        bail!("windows repl host is only available on windows")
    }
}

#[cfg(windows)]
fn run_windows_repl_impl(config: RadbConfig, initial_alias: Option<&str>) -> Result<()> {
    use rustyline::Editor;
    use rustyline::error::ReadlineError;
    use rustyline::history::DefaultHistory;

    let mut session = InteractiveSession::create(config, "windows-repl", initial_alias)?;
    let history_path = repl_history_file_path()?;

    if let Some(parent) = history_path.parent() {
        fs::create_dir_all(parent).with_context(|| format!("failed to create {}", parent.display()))?;
    }

    let mut editor = Editor::<WindowsReplHelper, DefaultHistory>::new()
        .context("failed to initialize windows repl line editor")?;
    editor.set_helper(Some(WindowsReplHelper::default()));
    let _ = editor.load_history(&history_path);

    loop {
        refresh_repl_completion(&mut editor, &session);
        let prompt = build_prompt(&session);
        let line = match editor.readline(&prompt) {
            Ok(line) => line,
            Err(ReadlineError::Interrupted) => {
                println!();
                continue;
            }
            Err(ReadlineError::Eof) => {
                println!();
                break;
            }
            Err(err) => return Err(err).context("failed to read repl input"),
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        let _ = editor.add_history_entry(trimmed);
        let status = execute_line(&mut session, trimmed)?;
        if status.signal == LoopSignal::Exit {
            break;
        }
    }

    let _ = editor.save_history(&history_path);
    Ok(())
}

#[cfg(windows)]
fn build_prompt(session: &InteractiveSession) -> String {
    let cwd = std::env::current_dir()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|_| "?".to_string());
    format!("{} {} $ ", session.prompt_prefix(), cwd)
}

#[cfg(windows)]
fn refresh_repl_completion(
    editor: &mut rustyline::Editor<WindowsReplHelper, rustyline::history::DefaultHistory>,
    session: &InteractiveSession,
) {
    let lines = session.completion_items(true).unwrap_or_default();
    if let Some(helper) = editor.helper_mut() {
        helper.update(lines);
    }
}

#[cfg(windows)]
fn repl_history_file_path() -> Result<PathBuf> {
    let base = dirs::data_dir().context("could not resolve user data directory for repl history")?;
    Ok(base.join("radb").join("repl").join("history.txt"))
}

#[cfg(windows)]
#[derive(Debug, Clone, Default)]
struct CompletionEntry {
    alias: String,
    status: String,
}

#[cfg(windows)]
#[derive(Debug, Default)]
struct WindowsReplHelper {
    entries: Vec<CompletionEntry>,
}

#[cfg(windows)]
impl WindowsReplHelper {
    fn update(&mut self, lines: Vec<String>) {
        self.entries.clear();
        self.entries.push(CompletionEntry {
            alias: "--clear".to_string(),
            status: "reset to (radb)".to_string(),
        });

        for line in lines {
            let mut parts = line.splitn(2, '\t');
            let Some(alias) = parts.next() else {
                continue;
            };
            if alias.trim().is_empty() {
                continue;
            }
            let status = parts.next().unwrap_or("unknown");
            self.entries.push(CompletionEntry {
                alias: alias.to_string(),
                status: status.to_string(),
            });
        }
    }
}

#[cfg(windows)]
impl rustyline::Helper for WindowsReplHelper {}

#[cfg(windows)]
impl rustyline::highlight::Highlighter for WindowsReplHelper {}

#[cfg(windows)]
impl rustyline::validate::Validator for WindowsReplHelper {}

#[cfg(windows)]
impl rustyline::hint::Hinter for WindowsReplHelper {
    type Hint = String;
}

#[cfg(windows)]
impl rustyline::completion::Completer for WindowsReplHelper {
    type Candidate = rustyline::completion::Pair;

    fn complete(
        &self,
        line: &str,
        pos: usize,
        _ctx: &rustyline::Context<'_>,
    ) -> rustyline::Result<(usize, Vec<Self::Candidate>)> {
        let current = &line[..pos];
        let trimmed = current.trim_start();
        let leading = current.len().saturating_sub(trimmed.len());

        if trimmed.is_empty() {
            return Ok((pos, Vec::new()));
        }

        if !trimmed.contains(char::is_whitespace) {
            let mut pairs = Vec::new();
            for candidate in command_candidates(&self.entries) {
                if candidate.starts_with(trimmed) {
                    pairs.push(rustyline::completion::Pair {
                        display: candidate.clone(),
                        replacement: candidate,
                    });
                }
            }
            return Ok((leading, pairs));
        }

        if !trimmed.starts_with("chdev ") {
            return Ok((pos, Vec::new()));
        }

        let fragment = trimmed[6..].trim_start();
        let start = pos.saturating_sub(fragment.len());

        let mut pairs = Vec::new();
        for entry in &self.entries {
            if entry.alias.starts_with(fragment) {
                pairs.push(rustyline::completion::Pair {
                    display: format!("{} -- {}", entry.alias, entry.status),
                    replacement: entry.alias.clone(),
                });
            }
        }
        Ok((start, pairs))
    }
}

#[cfg(windows)]
fn command_candidates(entries: &[CompletionEntry]) -> Vec<String> {
    let mut items = vec![
        "adb",
        "cat",
        "cd",
        "chdev",
        "clear",
        "cls",
        "deactivate",
        "echo",
        "exit",
        "grep",
        "help",
        "ls",
        "pwd",
    ]
    .into_iter()
    .map(str::to_string)
    .collect::<Vec<_>>();

    for entry in entries {
        if !entry.alias.starts_with('-') {
            items.push(entry.alias.clone());
        }
    }

    items.sort_unstable();
    items.dedup();
    items
}

fn execute_line(session: &mut InteractiveSession, line: &str) -> Result<ExecStatus> {
    let pipelines = parse_line(line)?;
    if pipelines.is_empty() {
        return Ok(ExecStatus {
            code: 0,
            signal: LoopSignal::Continue,
        });
    }

    let mut last = ExecStatus {
        code: 0,
        signal: LoopSignal::Continue,
    };
    for pipeline in &pipelines {
        last = execute_pipeline(session, pipeline)?;
        if last.signal == LoopSignal::Exit || last.code != 0 {
            break;
        }
    }
    Ok(last)
}

fn execute_pipeline(session: &mut InteractiveSession, pipeline: &ParsedPipeline) -> Result<ExecStatus> {
    if pipeline.commands.len() == 1 {
        return execute_single_command(session, &pipeline.commands[0]);
    }

    if let Some(status) = with_parent_ctrl_c_guard(|| try_streaming_grep_pipeline(session, pipeline))? {
        return Ok(status);
    }

    let mut pipe_input: Option<Vec<u8>> = None;
    let mut last_code = 0;

    for (index, command) in pipeline.commands.iter().enumerate() {
        let is_last = index + 1 == pipeline.commands.len();
        let outcome = execute_capture_command(session, command, pipe_input.take())?;
        if !outcome.stderr.is_empty() {
            eprint!("{}", String::from_utf8_lossy(&outcome.stderr));
        }

        last_code = outcome.status;
        if !is_last {
            pipe_input = Some(outcome.stdout);
        } else if !outcome.stdout.is_empty() {
            print!("{}", String::from_utf8_lossy(&outcome.stdout));
        }

        if outcome.status != 0 {
            break;
        }
    }

    Ok(ExecStatus {
        code: last_code,
        signal: LoopSignal::Continue,
    })
}

fn try_streaming_grep_pipeline(
    session: &mut InteractiveSession,
    pipeline: &ParsedPipeline,
) -> Result<Option<ExecStatus>> {
    if pipeline.commands.len() != 2 {
        return Ok(None);
    }

    let producer = normalize_bang_command(&pipeline.commands[0].argv);
    let consumer = normalize_bang_command(&pipeline.commands[1].argv);
    if producer.is_empty() || consumer.is_empty() {
        return Ok(None);
    }
    if consumer[0] != "grep" {
        return Ok(None);
    }

    let grep_args = match parse_grep_args(&consumer[1..]) {
        Ok(parsed) => parsed,
        Err(outcome) => {
            if !outcome.stderr.is_empty() {
                eprint!("{}", String::from_utf8_lossy(&outcome.stderr));
            }
            return Ok(Some(ExecStatus {
                code: outcome.status,
                signal: LoopSignal::Continue,
            }));
        }
    };

    if !grep_args.files.is_empty() {
        return Ok(None);
    }

    let regex = RegexBuilder::new(&grep_args.pattern)
        .case_insensitive(grep_args.case_insensitive)
        .build()
        .with_context(|| format!("invalid regex pattern: {}", grep_args.pattern))?;

    let mut child = spawn_pipeline_producer(session, &producer)?;
    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill();
        return Ok(None);
    };
    let mut reader = std::io::BufReader::new(stdout);
    let mut line = String::new();
    loop {
        line.clear();
        let read = reader.read_line(&mut line)?;
        if read == 0 {
            break;
        }
        let candidate = line.trim_end_matches(['\n', '\r']);
        if regex.is_match(candidate) {
            println!("{candidate}");
        }
    }

    let status = child
        .wait()
        .context("failed to wait for streaming pipeline producer")?;
    let code = status.code().unwrap_or(1);
    Ok(Some(ExecStatus {
        code,
        signal: LoopSignal::Continue,
    }))
}

fn spawn_pipeline_producer(session: &InteractiveSession, argv: &[String]) -> Result<Child> {
    let name = argv[0].as_str();
    match resolve_command(session, name) {
        CommandKind::Adb => {
            let mut adb_args = argv[1..].to_vec();
            if let Some(target) = session.active_target()
                && !has_explicit_target(&adb_args)
            {
                adb_args = rewrite_args_for_alias(&adb_args, target);
            }
            let child = Command::new(session.adb_path())
                .args(&adb_args)
                .stdin(Stdio::inherit())
                .stdout(Stdio::piped())
                .stderr(Stdio::inherit())
                .spawn()
                .with_context(|| format!("failed to run adb at {}", session.adb_path().display()))?;
            Ok(child)
        }
        CommandKind::External => {
            let child = Command::new(&argv[0])
                .args(&argv[1..])
                .stdin(Stdio::inherit())
                .stdout(Stdio::piped())
                .stderr(Stdio::inherit())
                .spawn()
                .with_context(|| format!("failed to run external command: {}", argv[0]))?;
            Ok(child)
        }
        _ => bail!("streaming pipelines currently support adb/external command producers"),
    }
}

fn execute_single_command(
    session: &mut InteractiveSession,
    command: &ParsedCommand,
) -> Result<ExecStatus> {
    let normalized = normalize_bang_command(&command.argv);
    if normalized.is_empty() {
        return Ok(ExecStatus {
            code: 0,
            signal: LoopSignal::Continue,
        });
    }

    let name = normalized[0].as_str();
    let args = &normalized[1..];
    match resolve_command(session, name) {
        CommandKind::SessionBuiltin(SessionBuiltin::Chdev) => handle_chdev(session, args),
        CommandKind::SessionBuiltin(SessionBuiltin::Deactivate)
        | CommandKind::SessionBuiltin(SessionBuiltin::Exit) => {
            session.clear_context();
            Ok(ExecStatus {
                code: 0,
                signal: LoopSignal::Exit,
            })
        }
        CommandKind::SessionBuiltin(SessionBuiltin::Cd) => handle_cd(args),
        CommandKind::SessionBuiltin(SessionBuiltin::Help) => {
            print_help();
            Ok(ExecStatus {
                code: 0,
                signal: LoopSignal::Continue,
            })
        }
        CommandKind::Alias(alias) => {
            let outcome = with_parent_ctrl_c_guard(|| {
                safe_outcome(session.run_alias_command_once(alias, args, ExecIoMode::Inherit))
            });
            if !outcome.stderr.is_empty() {
                eprint!("{}", String::from_utf8_lossy(&outcome.stderr));
            }
            Ok(ExecStatus {
                code: outcome.status,
                signal: LoopSignal::Continue,
            })
        }
        CommandKind::Adb => {
            let outcome = with_parent_ctrl_c_guard(|| {
                safe_outcome(session.run_adb_command(args, ExecIoMode::Inherit))
            });
            Ok(ExecStatus {
                code: outcome.status,
                signal: LoopSignal::Continue,
            })
        }
        CommandKind::ReplBuiltin(name) => {
            let outcome = safe_outcome(run_repl_builtin(name, args, None));
            if !outcome.stdout.is_empty() {
                print!("{}", String::from_utf8_lossy(&outcome.stdout));
            }
            if !outcome.stderr.is_empty() {
                eprint!("{}", String::from_utf8_lossy(&outcome.stderr));
            }
            Ok(ExecStatus {
                code: outcome.status,
                signal: LoopSignal::Continue,
            })
        }
        CommandKind::External => {
            let code = match with_parent_ctrl_c_guard(|| run_external_inherit(&normalized)) {
                Ok(code) => code,
                Err(err) => {
                    eprintln!("error: {err:#}");
                    1
                }
            };
            Ok(ExecStatus {
                code,
                signal: LoopSignal::Continue,
            })
        }
    }
}

fn execute_capture_command(
    session: &InteractiveSession,
    command: &ParsedCommand,
    stdin: Option<Vec<u8>>,
) -> Result<ExecOutcome> {
    let normalized = normalize_bang_command(&command.argv);
    if normalized.is_empty() {
        return Ok(ExecOutcome {
            status: 0,
            stdout: Vec::new(),
            stderr: Vec::new(),
        });
    }

    let name = normalized[0].as_str();
    let args = &normalized[1..];
    match resolve_command(session, name) {
        CommandKind::SessionBuiltin(_) => Ok(ExecOutcome {
            status: 1,
            stdout: Vec::new(),
            stderr: b"control commands are not allowed inside pipelines\n".to_vec(),
        }),
        CommandKind::Alias(alias) => Ok(safe_outcome(session.run_alias_command_once(
            alias,
            args,
            ExecIoMode::Capture { stdin },
        ))),
        CommandKind::Adb => Ok(safe_outcome(
            session.run_adb_command(args, ExecIoMode::Capture { stdin }),
        )),
        CommandKind::ReplBuiltin(name) => Ok(safe_outcome(run_repl_builtin(name, args, stdin))),
        CommandKind::External => Ok(safe_outcome(run_external_capture(
            &normalized,
            stdin.as_deref(),
        ))),
    }
}

fn handle_chdev(session: &mut InteractiveSession, args: &[String]) -> Result<ExecStatus> {
    if args.len() == 1 && args[0] == "--clear" {
        session.clear_context();
        return Ok(ExecStatus {
            code: 0,
            signal: LoopSignal::Continue,
        });
    }
    if args.len() != 1 {
        eprintln!("usage: chdev <alias> | chdev --clear");
        return Ok(ExecStatus {
            code: 1,
            signal: LoopSignal::Continue,
        });
    }
    match session.activate_alias(&args[0]) {
        Ok(()) => Ok(ExecStatus {
            code: 0,
            signal: LoopSignal::Continue,
        }),
        Err(err) => {
            eprintln!("failed to activate alias {}: {err:#}", args[0]);
            Ok(ExecStatus {
                code: 1,
                signal: LoopSignal::Continue,
            })
        }
    }
}

fn print_help() {
    println!("radb repl commands:");
    println!("  cd [path]           change current working directory");
    println!("  chdev <alias>       switch active alias in current session");
    println!("  chdev --clear       clear active context and return to (radb)");
    println!("  deactivate          exit repl and cleanup runtime resources");
    println!("  exit                alias of deactivate");
    println!("  help                show this help");
    println!("  alias commands:     <alias> <adb-args...> (one-shot adb)");
    println!("  builtins:           ls cat grep pwd echo clear cls");
    println!("  operators:          | &&");
}

fn run_external_inherit(argv: &[String]) -> Result<i32> {
    let Some(program) = argv.first() else {
        return Ok(0);
    };
    let status = Command::new(program)
        .args(&argv[1..])
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
        .with_context(|| format!("failed to run external command: {program}"))?;
    Ok(status.code().unwrap_or(1))
}

fn run_external_capture(argv: &[String], stdin: Option<&[u8]>) -> Result<ExecOutcome> {
    let Some(program) = argv.first() else {
        return Ok(ExecOutcome {
            status: 0,
            stdout: Vec::new(),
            stderr: Vec::new(),
        });
    };

    if stdin.is_none() {
        let output = Command::new(program)
            .args(&argv[1..])
            .output()
            .with_context(|| format!("failed to run external command: {program}"))?;
        return Ok(ExecOutcome {
            status: output.status.code().unwrap_or(1),
            stdout: output.stdout,
            stderr: output.stderr,
        });
    }

    let mut child = Command::new(program)
        .args(&argv[1..])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("failed to run external command: {program}"))?;
    if let Some(bytes) = stdin
        && let Some(mut pipe) = child.stdin.take()
    {
        pipe.write_all(bytes)
            .with_context(|| format!("failed to write stdin for external command: {program}"))?;
    }
    let output = child
        .wait_with_output()
        .with_context(|| format!("failed to collect output for external command: {program}"))?;
    Ok(ExecOutcome {
        status: output.status.code().unwrap_or(1),
        stdout: output.stdout,
        stderr: output.stderr,
    })
}

fn handle_cd(args: &[String]) -> Result<ExecStatus> {
    if args.len() > 1 {
        eprintln!("usage: cd [path]");
        return Ok(ExecStatus {
            code: 1,
            signal: LoopSignal::Continue,
        });
    }

    let target = if let Some(path) = args.first() {
        PathBuf::from(path)
    } else {
        dirs::home_dir().ok_or_else(|| anyhow::anyhow!("failed to resolve home directory"))?
    };

    match std::env::set_current_dir(&target) {
        Ok(()) => Ok(ExecStatus {
            code: 0,
            signal: LoopSignal::Continue,
        }),
        Err(err) => {
            eprintln!("cd: {}: {err}", target.display());
            Ok(ExecStatus {
                code: 1,
                signal: LoopSignal::Continue,
            })
        }
    }
}

fn run_repl_builtin(name: &str, args: &[String], stdin: Option<Vec<u8>>) -> Result<ExecOutcome> {
    match name {
        "pwd" => {
            let cwd = std::env::current_dir().context("failed to resolve current directory")?;
            Ok(ExecOutcome {
                status: 0,
                stdout: format!("{}\n", cwd.display()).into_bytes(),
                stderr: Vec::new(),
            })
        }
        "echo" => Ok(ExecOutcome {
            status: 0,
            stdout: format!("{}\n", args.join(" ")).into_bytes(),
            stderr: Vec::new(),
        }),
        "clear" | "cls" => run_builtin_clear(args),
        "ls" => run_builtin_ls(args),
        "cat" => run_builtin_cat(args, stdin),
        "grep" => run_builtin_grep(args, stdin),
        _ => Ok(ExecOutcome {
            status: 1,
            stdout: Vec::new(),
            stderr: format!("unknown repl builtin: {name}\n").into_bytes(),
        }),
    }
}

fn run_builtin_clear(args: &[String]) -> Result<ExecOutcome> {
    if !args.is_empty() {
        return Ok(ExecOutcome {
            status: 2,
            stdout: Vec::new(),
            stderr: b"clear: this command does not accept arguments\nusage: clear\n".to_vec(),
        });
    }

    let mut stdout = std::io::stdout();
    stdout
        .execute(Clear(ClearType::All))
        .context("failed to clear terminal")?;
    stdout
        .execute(MoveTo(0, 0))
        .context("failed to move cursor after clear")?;

    Ok(ExecOutcome {
        status: 0,
        stdout: Vec::new(),
        stderr: Vec::new(),
    })
}

fn run_builtin_ls(args: &[String]) -> Result<ExecOutcome> {
    if let Some(option) = args.iter().find(|arg| arg.starts_with('-')) {
        return Ok(ExecOutcome {
            status: 2,
            stdout: Vec::new(),
            stderr: format!("ls: unsupported option: {option}\nusage: ls [path]\n").into_bytes(),
        });
    }
    if args.len() > 1 {
        return Ok(ExecOutcome {
            status: 2,
            stdout: Vec::new(),
            stderr: b"ls: too many arguments\nusage: ls [path]\n".to_vec(),
        });
    }

    let target = args.first().map(String::as_str).unwrap_or(".");
    let mut entries = Vec::new();
    for entry in fs::read_dir(target).with_context(|| format!("failed to list directory: {target}"))? {
        let entry = entry.with_context(|| format!("failed to read directory entry in {target}"))?;
        entries.push(entry.file_name().to_string_lossy().to_string());
    }
    entries.sort_unstable();
    let stdout = if entries.is_empty() {
        Vec::new()
    } else {
        format!("{}\n", entries.join("\n")).into_bytes()
    };
    Ok(ExecOutcome {
        status: 0,
        stdout,
        stderr: Vec::new(),
    })
}

fn run_builtin_cat(args: &[String], stdin: Option<Vec<u8>>) -> Result<ExecOutcome> {
    if let Some(option) = args.iter().find(|arg| arg.starts_with('-')) {
        return Ok(ExecOutcome {
            status: 2,
            stdout: Vec::new(),
            stderr: format!("cat: unsupported option: {option}\nusage: cat [file...]\n").into_bytes(),
        });
    }

    if args.is_empty() {
        return Ok(ExecOutcome {
            status: 0,
            stdout: stdin.unwrap_or_default(),
            stderr: Vec::new(),
        });
    }

    let mut out = Vec::new();
    for path in args {
        let bytes = fs::read(path).with_context(|| format!("failed to read file: {path}"))?;
        out.extend_from_slice(&bytes);
    }
    Ok(ExecOutcome {
        status: 0,
        stdout: out,
        stderr: Vec::new(),
    })
}

fn run_builtin_grep(args: &[String], stdin: Option<Vec<u8>>) -> Result<ExecOutcome> {
    let parsed = match parse_grep_args(args) {
        Ok(parsed) => parsed,
        Err(outcome) => return Ok(outcome),
    };
    let pattern = parsed.pattern;

    let regex = match RegexBuilder::new(&pattern)
        .case_insensitive(parsed.case_insensitive)
        .build()
    {
        Ok(regex) => regex,
        Err(err) => {
            return Ok(ExecOutcome {
                status: 1,
                stdout: Vec::new(),
                stderr: format!("invalid regex pattern: {err}\n").into_bytes(),
            });
        }
    };

    let source = if !parsed.files.is_empty() {
        let mut data = String::new();
        for file in &parsed.files {
            let raw = fs::read_to_string(file)
                .with_context(|| format!("failed to read grep input file: {file}"))?;
            data.push_str(&raw);
            if !raw.ends_with('\n') {
                data.push('\n');
            }
        }
        data
    } else {
        String::from_utf8_lossy(&stdin.unwrap_or_default()).to_string()
    };

    let mut matched = Vec::new();
    for line in source.lines() {
        if regex.is_match(line) {
            matched.push(line.to_string());
        }
    }

    let status = if matched.is_empty() { 1 } else { 0 };
    let stdout = if matched.is_empty() {
        Vec::new()
    } else {
        format!("{}\n", matched.join("\n")).into_bytes()
    };
    Ok(ExecOutcome {
        status,
        stdout,
        stderr: Vec::new(),
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct GrepArgs {
    pattern: String,
    files: Vec<String>,
    case_insensitive: bool,
}

fn parse_grep_args(args: &[String]) -> std::result::Result<GrepArgs, ExecOutcome> {
    if args.is_empty() {
        return Err(ExecOutcome {
            status: 1,
            stdout: Vec::new(),
            stderr: b"usage: grep <pattern> [file...]\n".to_vec(),
        });
    }

    let mut pattern: Option<String> = None;
    let mut files = Vec::new();
    let mut case_insensitive = false;
    let mut expect_pattern_from_e = false;
    let mut stop_option_parsing = false;

    for arg in args {
        if expect_pattern_from_e {
            pattern = Some(arg.clone());
            expect_pattern_from_e = false;
            continue;
        }

        if !stop_option_parsing && arg == "--" {
            stop_option_parsing = true;
            continue;
        }

        if !stop_option_parsing && arg.starts_with('-') && arg.len() > 1 {
            let mut chars = arg[1..].chars().peekable();
            while let Some(ch) = chars.next() {
                match ch {
                    'E' => {}
                    'i' => case_insensitive = true,
                    'e' => {
                        let rest: String = chars.collect();
                        if rest.is_empty() {
                            expect_pattern_from_e = true;
                        } else {
                            pattern = Some(rest);
                        }
                        break;
                    }
                    _ => {
                        return Err(ExecOutcome {
                            status: 2,
                            stdout: Vec::new(),
                            stderr: format!(
                                "grep: unsupported option: -{ch}\nusage: grep [-Ei] <pattern> [file...]\n"
                            )
                            .into_bytes(),
                        });
                    }
                }
            }
            continue;
        }

        if pattern.is_none() {
            pattern = Some(arg.clone());
        } else {
            files.push(arg.clone());
        }
    }

    if expect_pattern_from_e {
        return Err(ExecOutcome {
            status: 2,
            stdout: Vec::new(),
            stderr: b"grep: option -e requires a pattern\nusage: grep [-Ei] <pattern> [file...]\n"
                .to_vec(),
        });
    }

    let Some(pattern) = pattern else {
        return Err(ExecOutcome {
            status: 1,
            stdout: Vec::new(),
            stderr: b"usage: grep [-Ei] <pattern> [file...]\n".to_vec(),
        });
    };

    Ok(GrepArgs {
        pattern,
        files,
        case_insensitive,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SessionBuiltin {
    Cd,
    Chdev,
    Deactivate,
    Exit,
    Help,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CommandKind<'a> {
    SessionBuiltin(SessionBuiltin),
    Alias(&'a str),
    Adb,
    ReplBuiltin(&'a str),
    External,
}

fn resolve_command<'a>(session: &'a InteractiveSession, name: &'a str) -> CommandKind<'a> {
    match name {
        "cd" => return CommandKind::SessionBuiltin(SessionBuiltin::Cd),
        "chdev" => return CommandKind::SessionBuiltin(SessionBuiltin::Chdev),
        "deactivate" => return CommandKind::SessionBuiltin(SessionBuiltin::Deactivate),
        "exit" => return CommandKind::SessionBuiltin(SessionBuiltin::Exit),
        "help" => return CommandKind::SessionBuiltin(SessionBuiltin::Help),
        _ => {}
    }

    if session.config().profiles.contains_key(name) {
        return CommandKind::Alias(name);
    }

    if name == "adb" {
        return CommandKind::Adb;
    }

    match name {
        "ls" | "cat" | "grep" | "pwd" | "echo" | "clear" | "cls" => {
            CommandKind::ReplBuiltin(name)
        }
        _ => CommandKind::External,
    }
}

fn normalize_bang_command(argv: &[String]) -> Vec<String> {
    let mut normalized = argv.to_vec();
    if let Some(first) = normalized.first_mut()
        && let Some(stripped) = first.strip_prefix('!')
        && !stripped.is_empty()
    {
        *first = stripped.to_string();
    }
    normalized
}

fn parse_line(line: &str) -> Result<Vec<ParsedPipeline>> {
    let tokens = tokenize(line)?;
    if tokens.is_empty() {
        return Ok(Vec::new());
    }

    let mut pipelines = Vec::new();
    let mut current_pipeline: Vec<ParsedCommand> = Vec::new();
    let mut current_argv: Vec<String> = Vec::new();

    for token in tokens {
        match token {
            Token::Word(word) => current_argv.push(word),
            Token::Pipe => {
                if current_argv.is_empty() {
                    bail!("invalid syntax near '|'");
                }
                current_pipeline.push(ParsedCommand { argv: current_argv });
                current_argv = Vec::new();
            }
            Token::AndAnd => {
                if current_argv.is_empty() {
                    bail!("invalid syntax near '&&'");
                }
                current_pipeline.push(ParsedCommand { argv: current_argv });
                current_argv = Vec::new();
                if current_pipeline.is_empty() {
                    bail!("empty command group before '&&'");
                }
                pipelines.push(ParsedPipeline {
                    commands: current_pipeline,
                });
                current_pipeline = Vec::new();
            }
        }
    }

    if current_argv.is_empty() {
        bail!("missing command at end of line");
    }
    current_pipeline.push(ParsedCommand { argv: current_argv });
    pipelines.push(ParsedPipeline {
        commands: current_pipeline,
    });
    Ok(pipelines)
}

fn tokenize(line: &str) -> Result<Vec<Token>> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut chars = line.chars().peekable();
    let mut in_quote: Option<char> = None;
    let mut escape = false;

    while let Some(ch) = chars.next() {
        if escape {
            current.push(ch);
            escape = false;
            continue;
        }

        if let Some(quote) = in_quote {
            if ch == quote {
                in_quote = None;
            } else if ch == '\\' && quote == '"' {
                escape = true;
            } else {
                current.push(ch);
            }
            continue;
        }

        match ch {
            '\'' | '"' => in_quote = Some(ch),
            '\\' => escape = true,
            '|' => {
                flush_word(&mut current, &mut tokens);
                tokens.push(Token::Pipe);
            }
            '&' => {
                if matches!(chars.peek(), Some('&')) {
                    let _ = chars.next();
                    flush_word(&mut current, &mut tokens);
                    tokens.push(Token::AndAnd);
                } else {
                    current.push('&');
                }
            }
            ch if ch.is_whitespace() => flush_word(&mut current, &mut tokens),
            _ => current.push(ch),
        }
    }

    if escape {
        current.push('\\');
    }
    if in_quote.is_some() {
        bail!("unterminated quoted string");
    }
    flush_word(&mut current, &mut tokens);
    Ok(tokens)
}

fn flush_word(current: &mut String, tokens: &mut Vec<Token>) {
    if current.is_empty() {
        return;
    }
    tokens.push(Token::Word(std::mem::take(current)));
}

fn safe_outcome(result: Result<ExecOutcome>) -> ExecOutcome {
    match result {
        Ok(outcome) => outcome,
        Err(err) => ExecOutcome {
            status: 1,
            stdout: Vec::new(),
            stderr: format!("error: {err:#}\n").into_bytes(),
        },
    }
}

fn with_parent_ctrl_c_guard<F, T>(action: F) -> T
where
    F: FnOnce() -> T,
{
    #[cfg(windows)]
    {
        CTRL_C_INTERRUPTED.store(false, Ordering::SeqCst);
        // SAFETY: Installs a temporary control handler for the current process
        // during foreground command execution.
        unsafe {
            let _ = SetConsoleCtrlHandler(Some(repl_ctrl_handler), 1);
        }

        let output = action();

        // SAFETY: Removes the temporary control handler and restores default behavior.
        unsafe {
            let _ = SetConsoleCtrlHandler(Some(repl_ctrl_handler), 0);
        }
        CTRL_C_INTERRUPTED.store(false, Ordering::SeqCst);
        return output;
    }

    #[cfg(not(windows))]
    {
        action()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pipe_and_and_groups() {
        let pipelines = parse_line("adb logcat | grep crash && echo done").expect("parse");
        assert_eq!(pipelines.len(), 2);
        assert_eq!(pipelines[0].commands.len(), 2);
        assert_eq!(pipelines[1].commands.len(), 1);
        assert_eq!(pipelines[0].commands[0].argv, vec!["adb", "logcat"]);
        assert_eq!(pipelines[0].commands[1].argv, vec!["grep", "crash"]);
    }

    #[test]
    fn parses_quoted_arguments() {
        let pipelines = parse_line("grep \"hello world\" app.log").expect("parse");
        assert_eq!(pipelines.len(), 1);
        assert_eq!(
            pipelines[0].commands[0].argv,
            vec!["grep", "hello world", "app.log"]
        );
    }

    #[test]
    fn keeps_regex_pipe_inside_quoted_grep_pattern() {
        let pipelines =
            parse_line("adb shell logcat -b all | grep \"netd|ConnectivityService|test\" -Ei")
                .expect("parse");
        assert_eq!(pipelines.len(), 1);
        assert_eq!(pipelines[0].commands.len(), 2);
        assert_eq!(
            pipelines[0].commands[0].argv,
            vec!["adb", "shell", "logcat", "-b", "all"]
        );
        assert_eq!(
            pipelines[0].commands[1].argv,
            vec!["grep", "netd|ConnectivityService|test", "-Ei"]
        );
    }

    #[test]
    fn grep_builtin_filters_stdin() {
        let output = run_builtin_grep(
            &["error".to_string()],
            Some(b"ok\nerror line\nfine\n".to_vec()),
        )
        .expect("grep");
        assert_eq!(output.status, 0);
        assert_eq!(String::from_utf8_lossy(&output.stdout), "error line\n");
    }

    #[test]
    fn cat_builtin_reads_pipeline_input_without_files() {
        let output =
            run_builtin_cat(&[], Some(b"line-a\nline-b\n".to_vec())).expect("cat from stdin");
        assert_eq!(output.status, 0);
        assert_eq!(String::from_utf8_lossy(&output.stdout), "line-a\nline-b\n");
    }

    #[test]
    fn ls_builtin_rejects_unsupported_option() {
        let output = run_builtin_ls(&["-al".to_string()]).expect("ls");
        assert_eq!(output.status, 2);
        assert!(String::from_utf8_lossy(&output.stderr).contains("unsupported option"));
    }

    #[test]
    fn grep_parses_case_insensitive_flag_after_pattern() {
        let output = run_builtin_grep(
            &["netd|system|test".to_string(), "-Ei".to_string()],
            Some(b"System Ready\nfoo\n".to_vec()),
        )
        .expect("grep");
        assert_eq!(output.status, 0);
        assert!(String::from_utf8_lossy(&output.stdout).contains("System Ready"));
    }

    #[test]
    fn normalize_bang_command_strips_prefix() {
        let normalized = normalize_bang_command(&["!cls".to_string()]);
        assert_eq!(normalized, vec!["cls".to_string()]);
    }
}
