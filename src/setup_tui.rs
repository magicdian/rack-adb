use std::time::Duration;

use anyhow::{Context, Result, bail};
use crossterm::event::{self, Event, KeyCode, KeyEventKind};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Constraint, Direction, Layout};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Text};
use ratatui::widgets::{Block, Borders, Paragraph, Tabs, Wrap};

use crate::adb::Adb;
use crate::config::{
    DeviceProfile, RadbConfig, UpstreamRef, find_alias_command_conflict, validate_alias,
};
use crate::discovery::{
    DiscoveredProfile, ImportOutcome, discover_live_profiles, ensure_unique_alias,
    import_single_profile,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProfileKind {
    Usb,
    TcpDirect,
    TcpForward,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ViaKind {
    Usb,
    TcpDirect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditorField {
    Alias,
    Kind,
    UsbSerial,
    TcpHost,
    TcpPort,
    ForwardViaKind,
    ForwardViaSerial,
    ForwardViaHost,
    ForwardViaPort,
    ForwardRemotePort,
}

#[derive(Debug, Clone)]
struct ProfileEditor {
    original_alias: Option<String>,
    alias: String,
    kind: ProfileKind,
    usb_serial: String,
    tcp_host: String,
    tcp_port: String,
    forward_via_kind: ViaKind,
    forward_via_serial: String,
    forward_via_host: String,
    forward_via_port: String,
    forward_remote_port: String,
    field_index: usize,
}

impl ProfileEditor {
    fn for_new(default_alias: String) -> Self {
        Self {
            original_alias: None,
            alias: default_alias,
            kind: ProfileKind::Usb,
            usb_serial: "REPLACE_ME_SERIAL".to_string(),
            tcp_host: "192.168.10.23".to_string(),
            tcp_port: "5555".to_string(),
            forward_via_kind: ViaKind::Usb,
            forward_via_serial: "REPLACE_ME_SERIAL".to_string(),
            forward_via_host: "192.168.10.23".to_string(),
            forward_via_port: "5555".to_string(),
            forward_remote_port: "5555".to_string(),
            field_index: 0,
        }
    }

    fn from_existing(alias: &str, profile: &DeviceProfile) -> Self {
        let mut editor = Self::for_new(alias.to_string());
        editor.original_alias = Some(alias.to_string());
        editor.alias = alias.to_string();

        match profile {
            DeviceProfile::Usb { serial } => {
                editor.kind = ProfileKind::Usb;
                editor.usb_serial = serial.clone();
            }
            DeviceProfile::TcpDirect { host, port } => {
                editor.kind = ProfileKind::TcpDirect;
                editor.tcp_host = host.clone();
                editor.tcp_port = port.to_string();
            }
            DeviceProfile::TcpForward { via, remote_port } => {
                editor.kind = ProfileKind::TcpForward;
                editor.forward_remote_port = remote_port.to_string();
                match via {
                    UpstreamRef::Usb { serial } => {
                        editor.forward_via_kind = ViaKind::Usb;
                        editor.forward_via_serial = serial.clone();
                    }
                    UpstreamRef::TcpDirect { host, port } => {
                        editor.forward_via_kind = ViaKind::TcpDirect;
                        editor.forward_via_host = host.clone();
                        editor.forward_via_port = port.to_string();
                    }
                }
            }
        }
        editor
    }

    fn visible_fields(&self) -> Vec<EditorField> {
        let mut fields = vec![EditorField::Alias, EditorField::Kind];
        match self.kind {
            ProfileKind::Usb => fields.push(EditorField::UsbSerial),
            ProfileKind::TcpDirect => {
                fields.push(EditorField::TcpHost);
                fields.push(EditorField::TcpPort);
            }
            ProfileKind::TcpForward => {
                fields.push(EditorField::ForwardViaKind);
                match self.forward_via_kind {
                    ViaKind::Usb => fields.push(EditorField::ForwardViaSerial),
                    ViaKind::TcpDirect => {
                        fields.push(EditorField::ForwardViaHost);
                        fields.push(EditorField::ForwardViaPort);
                    }
                }
                fields.push(EditorField::ForwardRemotePort);
            }
        }
        fields
    }

    fn current_field(&self) -> EditorField {
        let fields = self.visible_fields();
        let idx = self.field_index.min(fields.len().saturating_sub(1));
        fields[idx]
    }

    fn move_next_field(&mut self) {
        let len = self.visible_fields().len();
        if len > 0 {
            self.field_index = (self.field_index + 1) % len;
        }
    }

    fn move_prev_field(&mut self) {
        let len = self.visible_fields().len();
        if len > 0 {
            self.field_index = (self.field_index + len - 1) % len;
        }
    }

    fn push_char(&mut self, ch: char) {
        if let Some(buffer) = self.current_text_mut() {
            buffer.push(ch);
        }
    }

    fn backspace(&mut self) {
        if let Some(buffer) = self.current_text_mut() {
            buffer.pop();
        }
    }

    fn cycle_current_choice(&mut self, forward: bool) {
        match self.current_field() {
            EditorField::Kind => {
                self.kind = match (self.kind, forward) {
                    (ProfileKind::Usb, true) => ProfileKind::TcpDirect,
                    (ProfileKind::TcpDirect, true) => ProfileKind::TcpForward,
                    (ProfileKind::TcpForward, true) => ProfileKind::Usb,
                    (ProfileKind::Usb, false) => ProfileKind::TcpForward,
                    (ProfileKind::TcpDirect, false) => ProfileKind::Usb,
                    (ProfileKind::TcpForward, false) => ProfileKind::TcpDirect,
                };
                self.field_index = self
                    .field_index
                    .min(self.visible_fields().len().saturating_sub(1));
            }
            EditorField::ForwardViaKind => {
                self.forward_via_kind = match (self.forward_via_kind, forward) {
                    (ViaKind::Usb, true) | (ViaKind::Usb, false) => ViaKind::TcpDirect,
                    (ViaKind::TcpDirect, true) | (ViaKind::TcpDirect, false) => ViaKind::Usb,
                };
                self.field_index = self
                    .field_index
                    .min(self.visible_fields().len().saturating_sub(1));
            }
            _ => {}
        }
    }

    fn current_text_mut(&mut self) -> Option<&mut String> {
        match self.current_field() {
            EditorField::Alias => Some(&mut self.alias),
            EditorField::UsbSerial => Some(&mut self.usb_serial),
            EditorField::TcpHost => Some(&mut self.tcp_host),
            EditorField::TcpPort => Some(&mut self.tcp_port),
            EditorField::ForwardViaSerial => Some(&mut self.forward_via_serial),
            EditorField::ForwardViaHost => Some(&mut self.forward_via_host),
            EditorField::ForwardViaPort => Some(&mut self.forward_via_port),
            EditorField::ForwardRemotePort => Some(&mut self.forward_remote_port),
            EditorField::Kind | EditorField::ForwardViaKind => None,
        }
    }
}

#[derive(Debug, Clone)]
struct UiState {
    tab: usize,
    profile_index: usize,
    discovery_index: usize,
    discovery: Vec<DiscoveredProfile>,
    profile_editor: Option<ProfileEditor>,
    message: String,
}

impl UiState {
    fn new() -> Self {
        Self {
            tab: 0,
            profile_index: 0,
            discovery_index: 0,
            discovery: Vec::new(),
            profile_editor: None,
            message: "按 q 退出并保存。Tab 切换视图。".to_string(),
        }
    }
}

pub fn run_setup_tui(config: &mut RadbConfig, adb: &Adb) -> Result<()> {
    enable_raw_mode().context("failed to enable raw mode")?;
    let mut stdout = std::io::stdout();
    execute!(stdout, EnterAlternateScreen).context("failed to enter alternate screen")?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend).context("failed to initialize terminal backend")?;

    let mut state = UiState::new();
    let result = run_loop(&mut terminal, config, adb, &mut state);

    disable_raw_mode().ok();
    execute!(terminal.backend_mut(), LeaveAlternateScreen).ok();
    terminal.show_cursor().ok();
    result
}

fn run_loop(
    terminal: &mut Terminal<CrosstermBackend<std::io::Stdout>>,
    config: &mut RadbConfig,
    adb: &Adb,
    state: &mut UiState,
) -> Result<()> {
    loop {
        terminal.draw(|f| draw_ui(f, config, state))?;

        if event::poll(Duration::from_millis(200))? {
            if let Event::Key(key) = event::read()? {
                if !matches!(key.kind, KeyEventKind::Press) {
                    continue;
                }
                if handle_key(key.code, config, adb, state)? {
                    break;
                }
            }
        }
    }
    Ok(())
}

fn handle_key(
    code: KeyCode,
    config: &mut RadbConfig,
    adb: &Adb,
    state: &mut UiState,
) -> Result<bool> {
    if state.profile_editor.is_some() {
        return handle_profile_editor_key(code, config, state);
    }

    match code {
        KeyCode::Char('q') | KeyCode::Esc => return Ok(true),
        KeyCode::Tab | KeyCode::Right => state.tab = (state.tab + 1) % 3,
        KeyCode::Left => state.tab = (state.tab + 2) % 3,
        _ => {}
    }

    match state.tab {
        0 => handle_general_key(code, config, state),
        1 => handle_profiles_key(code, config, state),
        _ => handle_discovery_key(code, config, adb, state)?,
    }

    Ok(false)
}

fn handle_general_key(code: KeyCode, config: &mut RadbConfig, state: &mut UiState) {
    match code {
        KeyCode::Char('a') => match which::which("adb") {
            Ok(path) => {
                config.adb_path = path.display().to_string();
                state.message = format!("已更新 adb_path: {}", config.adb_path);
            }
            Err(err) => {
                state.message = format!("自动发现 adb 失败: {err}");
            }
        },
        KeyCode::Char('b') => {
            if cfg!(windows) {
                state.message = "Windows 默认使用 REPL 交互模式，已忽略 bash 默认项".to_string();
                return;
            }
            config.default_shell = Some("bash".to_string());
            state.message = "默认 shell 已切换为 bash".to_string();
        }
        KeyCode::Char('z') => {
            if cfg!(windows) {
                state.message = "Windows 默认使用 REPL 交互模式，已忽略 zsh 默认项".to_string();
                return;
            }
            config.default_shell = Some("zsh".to_string());
            state.message = "默认 shell 已切换为 zsh".to_string();
        }
        _ => {}
    }
}

fn handle_profiles_key(code: KeyCode, config: &mut RadbConfig, state: &mut UiState) {
    let len = config.profiles.len();
    match code {
        KeyCode::Char('j') | KeyCode::Down => {
            if len > 0 {
                state.profile_index = (state.profile_index + 1).min(len - 1);
            }
        }
        KeyCode::Char('k') | KeyCode::Up => {
            state.profile_index = state.profile_index.saturating_sub(1);
        }
        KeyCode::Char('a') => {
            let alias = ensure_unique_alias(config, "profile");
            state.profile_editor = Some(ProfileEditor::for_new(alias.clone()));
            state.message = format!("正在新增 profile: {alias}，按 Enter 保存");
        }
        KeyCode::Enter => {
            if let Some(alias) = nth_alias(config, state.profile_index) {
                if let Some(profile) = config.profiles.get(&alias) {
                    state.profile_editor = Some(ProfileEditor::from_existing(&alias, profile));
                    state.message = format!("正在编辑 profile: {alias}，按 Enter 保存");
                }
            } else {
                state.message = "没有可编辑的 profile，请先按 a 新增".to_string();
            }
        }
        KeyCode::Char('d') => {
            if let Some(alias) = nth_alias(config, state.profile_index) {
                config.profiles.remove(&alias);
                state.profile_index = state.profile_index.saturating_sub(1);
                state.message = format!("已删除 profile: {alias}");
            }
        }
        _ => {}
    }
}

fn handle_profile_editor_key(
    code: KeyCode,
    config: &mut RadbConfig,
    state: &mut UiState,
) -> Result<bool> {
    let Some(editor) = state.profile_editor.as_mut() else {
        return Ok(false);
    };

    match code {
        KeyCode::Esc => {
            state.profile_editor = None;
            state.message = "已取消 profile 编辑".to_string();
        }
        KeyCode::Enter => match save_profile_editor(config, editor) {
            Ok(alias) => {
                state.profile_editor = None;
                state.profile_index = index_of_alias(config, &alias).unwrap_or(0);
                state.message = format!("已保存 profile: {alias}");
            }
            Err(err) => {
                state.message = format!("保存失败: {err}");
            }
        },
        KeyCode::Tab | KeyCode::Down => editor.move_next_field(),
        KeyCode::BackTab | KeyCode::Up => editor.move_prev_field(),
        KeyCode::Left => editor.cycle_current_choice(false),
        KeyCode::Right => editor.cycle_current_choice(true),
        KeyCode::Backspace => editor.backspace(),
        KeyCode::Char(' ') => editor.cycle_current_choice(true),
        KeyCode::Char(ch) => editor.push_char(ch),
        _ => {}
    }

    Ok(false)
}

fn handle_discovery_key(
    code: KeyCode,
    config: &mut RadbConfig,
    adb: &Adb,
    state: &mut UiState,
) -> Result<()> {
    match code {
        KeyCode::Char('r') => match discover_live_profiles(adb) {
            Ok(entries) => {
                state.discovery = entries;
                state.discovery_index = 0;
                sync_discovery_status(config, &mut state.discovery);
                state.message = format!("Discovery 已刷新，共 {} 项", state.discovery.len());
            }
            Err(err) => {
                state.message = format!("Discovery 刷新失败: {err}");
            }
        },
        KeyCode::Char('j') | KeyCode::Down => {
            if !state.discovery.is_empty() {
                state.discovery_index = (state.discovery_index + 1).min(state.discovery.len() - 1);
            }
        }
        KeyCode::Char('k') | KeyCode::Up => {
            state.discovery_index = state.discovery_index.saturating_sub(1);
        }
        KeyCode::Char('i') => {
            if let Some(entry) = state.discovery.get(state.discovery_index).cloned() {
                match import_single_profile(config, &entry) {
                    Ok(ImportOutcome::Created { alias }) => {
                        state.message = format!("已导入: {} -> {}", entry.alias, alias);
                    }
                    Ok(ImportOutcome::Updated { alias }) => {
                        state.message = format!("已更新现有 profile: {alias}");
                    }
                    Ok(ImportOutcome::Unchanged { alias }) => {
                        state.message = format!("目标已存在，无需重复导入: {alias}");
                    }
                    Err(err) => {
                        state.message = format!("导入失败: {err}");
                    }
                }
                sync_discovery_status(config, &mut state.discovery);
            } else {
                state.message = "当前没有可导入的发现项，请先按 r 刷新".to_string();
            }
        }
        KeyCode::Char('I') => {
            let mut created = 0usize;
            let mut updated = 0usize;
            let mut unchanged = 0usize;
            for entry in state.discovery.clone() {
                if let Ok(outcome) = import_single_profile(config, &entry) {
                    match outcome {
                        ImportOutcome::Created { .. } => created += 1,
                        ImportOutcome::Updated { .. } => updated += 1,
                        ImportOutcome::Unchanged { .. } => unchanged += 1,
                    }
                }
            }
            sync_discovery_status(config, &mut state.discovery);
            state.message = format!(
                "批量导入完成: 新建 {}，更新 {}，已存在 {}",
                created, updated, unchanged
            );
        }
        _ => {}
    }
    Ok(())
}

fn draw_ui(frame: &mut ratatui::Frame<'_>, config: &RadbConfig, state: &UiState) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Min(10),
            Constraint::Length(6),
        ])
        .split(frame.area());

    let titles = vec![
        Line::from("General"),
        Line::from("Profiles"),
        Line::from("Discovery"),
    ];
    let tabs = Tabs::new(titles)
        .block(Block::default().borders(Borders::ALL).title("radb setup"))
        .select(state.tab)
        .highlight_style(Style::default().add_modifier(Modifier::BOLD));
    frame.render_widget(tabs, chunks[0]);

    let content = match state.tab {
        0 => render_general(config),
        1 => render_profiles(config, state),
        _ => render_discovery(state, config),
    };
    frame.render_widget(content, chunks[1]);

    let footer = Paragraph::new(Text::from(vec![
        Line::from("快捷键: Tab/←→切页, q/Esc退出并保存"),
        Line::from("General: a自动发现adb b默认bash z默认zsh (Windows 默认 REPL)"),
        Line::from(
            "Profiles: a手动新增 Enter编辑 d删除 j/k移动; 编辑中: Enter保存 Esc取消 Tab/↑↓切字段 ←/→切类型",
        ),
        Line::from("Discovery: r刷新 i导入 I全部导入"),
        Line::from(format!("状态: {}", state.message)),
    ]))
    .block(Block::default().borders(Borders::ALL).title("Help"))
    .wrap(Wrap { trim: false });
    frame.render_widget(footer, chunks[2]);
}

fn render_general(config: &RadbConfig) -> Paragraph<'static> {
    Paragraph::new(Text::from(vec![
        Line::from(format!("adb_path: {}", config.adb_path)),
        Line::from(format!(
            "default_shell: {}",
            config.default_shell.as_deref().unwrap_or("未设置")
        )),
        Line::from("Windows 上默认进入 radb REPL，default_shell 仅在 Unix 生效。"),
        Line::from(""),
        Line::from("该页面用于首次引导和基础配置。"),
    ]))
    .block(Block::default().borders(Borders::ALL).title("General"))
}

fn render_profiles(config: &RadbConfig, state: &UiState) -> Paragraph<'static> {
    if let Some(editor) = &state.profile_editor {
        return render_profile_editor(editor);
    }

    let mut lines = vec![
        Line::from("Profile 列表"),
        Line::from("按 a 手动新增，按 Enter 编辑选中 target，按 d 删除配置。"),
        Line::from(""),
    ];
    if config.profiles.is_empty() {
        lines.push(Line::from("暂无 profile，按 a 新增"));
    } else {
        for (idx, (alias, profile)) in config.profiles.iter().enumerate() {
            let marker = if idx == state.profile_index { ">" } else { " " };
            let summary = profile_summary(profile);
            lines.push(Line::from(format!("{marker} {alias} [{summary}]")));
        }
    }

    Paragraph::new(Text::from(lines))
        .block(Block::default().borders(Borders::ALL).title("Profiles"))
}

fn render_profile_editor(editor: &ProfileEditor) -> Paragraph<'static> {
    let current = editor.current_field();
    let mut lines = vec![
        Line::from("Profile 编辑器"),
        Line::from("Enter 保存，Esc 取消，Tab/↑↓ 切换字段，←/→ 切换类型"),
        Line::from(""),
    ];

    lines.push(Line::from(format!(
        "{} alias = {}",
        marker(current, EditorField::Alias),
        editor.alias
    )));
    lines.push(Line::from(format!(
        "{} kind = {}",
        marker(current, EditorField::Kind),
        profile_kind_text(editor.kind)
    )));

    match editor.kind {
        ProfileKind::Usb => {
            lines.push(Line::from(format!(
                "{} serial = {}",
                marker(current, EditorField::UsbSerial),
                editor.usb_serial
            )));
        }
        ProfileKind::TcpDirect => {
            lines.push(Line::from(format!(
                "{} host = {}",
                marker(current, EditorField::TcpHost),
                editor.tcp_host
            )));
            lines.push(Line::from(format!(
                "{} port = {}",
                marker(current, EditorField::TcpPort),
                editor.tcp_port
            )));
        }
        ProfileKind::TcpForward => {
            lines.push(Line::from(format!(
                "{} via.kind = {}",
                marker(current, EditorField::ForwardViaKind),
                via_kind_text(editor.forward_via_kind)
            )));
            match editor.forward_via_kind {
                ViaKind::Usb => {
                    lines.push(Line::from(format!(
                        "{} via.serial = {}",
                        marker(current, EditorField::ForwardViaSerial),
                        editor.forward_via_serial
                    )));
                }
                ViaKind::TcpDirect => {
                    lines.push(Line::from(format!(
                        "{} via.host = {}",
                        marker(current, EditorField::ForwardViaHost),
                        editor.forward_via_host
                    )));
                    lines.push(Line::from(format!(
                        "{} via.port = {}",
                        marker(current, EditorField::ForwardViaPort),
                        editor.forward_via_port
                    )));
                }
            }
            lines.push(Line::from(format!(
                "{} remote_port = {}",
                marker(current, EditorField::ForwardRemotePort),
                editor.forward_remote_port
            )));
        }
    }

    Paragraph::new(Text::from(lines)).block(
        Block::default()
            .borders(Borders::ALL)
            .title("Profile Editor"),
    )
}

fn render_discovery(state: &UiState, config: &RadbConfig) -> Paragraph<'static> {
    let mut lines = vec![
        Line::from("Discovery 结果 (r 刷新，i 导入):"),
        Line::from(""),
    ];
    if state.discovery.is_empty() {
        lines.push(Line::from("暂无发现项，按 r 触发 live discovery"));
    } else {
        for (idx, entry) in state.discovery.iter().enumerate() {
            let marker = if idx == state.discovery_index {
                ">"
            } else {
                " "
            };
            let imported_flag = if is_discovery_imported(config, entry) {
                " imported"
            } else {
                ""
            };
            lines.push(Line::from(format!(
                "{marker} {} [{}] status={}{}",
                entry.alias,
                profile_summary(&entry.profile),
                entry.status,
                imported_flag
            )));
        }
    }
    Paragraph::new(Text::from(lines))
        .block(Block::default().borders(Borders::ALL).title("Discovery"))
}

fn save_profile_editor(config: &mut RadbConfig, editor: &ProfileEditor) -> Result<String> {
    let alias = editor.alias.trim().to_string();
    validate_alias(&alias)?;
    if let Some(conflict) = find_alias_command_conflict(
        config.profiles.keys().map(|value| value.as_str()),
        &alias,
        editor.original_alias.as_deref(),
    ) {
        bail!("别名命令名冲突: {alias} 与 {conflict}");
    }
    let profile = build_profile_from_editor(editor)?;

    if let Some(existing_alias) = &editor.original_alias {
        if existing_alias != &alias && config.profiles.contains_key(&alias) {
            bail!("别名已存在: {alias}");
        }
        if existing_alias != &alias {
            config.profiles.remove(existing_alias);
        }
    } else if config.profiles.contains_key(&alias) {
        bail!("别名已存在: {alias}");
    }

    config.profiles.insert(alias.clone(), profile);
    Ok(alias)
}

fn build_profile_from_editor(editor: &ProfileEditor) -> Result<DeviceProfile> {
    match editor.kind {
        ProfileKind::Usb => {
            let serial = non_empty(&editor.usb_serial, "usb serial")?;
            Ok(DeviceProfile::Usb { serial })
        }
        ProfileKind::TcpDirect => {
            let host = non_empty(&editor.tcp_host, "tcp host")?;
            let port = parse_port(&editor.tcp_port, "tcp port")?;
            Ok(DeviceProfile::TcpDirect { host, port })
        }
        ProfileKind::TcpForward => {
            let remote_port = parse_port(&editor.forward_remote_port, "forward remote_port")?;
            let via = match editor.forward_via_kind {
                ViaKind::Usb => {
                    let serial = non_empty(&editor.forward_via_serial, "forward via usb serial")?;
                    UpstreamRef::Usb { serial }
                }
                ViaKind::TcpDirect => {
                    let host = non_empty(&editor.forward_via_host, "forward via host")?;
                    let port = parse_port(&editor.forward_via_port, "forward via port")?;
                    UpstreamRef::TcpDirect { host, port }
                }
            };
            Ok(DeviceProfile::TcpForward { via, remote_port })
        }
    }
}

fn non_empty(value: &str, name: &str) -> Result<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        bail!("{name} 不能为空");
    }
    Ok(trimmed.to_string())
}

fn parse_port(value: &str, name: &str) -> Result<u16> {
    let port: u16 = value
        .trim()
        .parse()
        .with_context(|| format!("{name} 不是合法端口"))?;
    if port == 0 {
        bail!("{name} 必须大于 0");
    }
    Ok(port)
}

fn nth_alias(config: &RadbConfig, idx: usize) -> Option<String> {
    config.profiles.keys().nth(idx).cloned()
}

fn index_of_alias(config: &RadbConfig, alias: &str) -> Option<usize> {
    config.profiles.keys().position(|value| value == alias)
}

fn profile_summary(profile: &DeviceProfile) -> String {
    match profile {
        DeviceProfile::Usb { serial } => format!("usb serial={serial}"),
        DeviceProfile::TcpDirect { host, port } => format!("tcp-direct {host}:{port}"),
        DeviceProfile::TcpForward { via, remote_port } => {
            format!("tcp-forward via={} remote={remote_port}", via.to_endpoint())
        }
    }
}

fn marker(current: EditorField, field: EditorField) -> &'static str {
    if current == field { ">" } else { " " }
}

fn profile_kind_text(kind: ProfileKind) -> &'static str {
    match kind {
        ProfileKind::Usb => "usb",
        ProfileKind::TcpDirect => "tcp-direct",
        ProfileKind::TcpForward => "tcp-forward",
    }
}

fn via_kind_text(kind: ViaKind) -> &'static str {
    match kind {
        ViaKind::Usb => "usb",
        ViaKind::TcpDirect => "tcp-direct",
    }
}

fn sync_discovery_status(config: &RadbConfig, discovery: &mut [DiscoveredProfile]) {
    for entry in discovery {
        let base = entry
            .status
            .split_whitespace()
            .next()
            .unwrap_or("online")
            .to_string();
        entry.status = base;
        let _ = is_discovery_imported(config, entry);
    }
}

fn is_discovery_imported(config: &RadbConfig, entry: &DiscoveredProfile) -> bool {
    config
        .profiles
        .values()
        .any(|profile| profile == &entry.profile)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editor_save_can_rename_alias() {
        let mut config = RadbConfig::new("/usr/bin/adb".to_string());
        config.profiles.insert(
            "old_alias".to_string(),
            DeviceProfile::Usb {
                serial: "R3CT30XXXX".to_string(),
            },
        );

        let mut editor = ProfileEditor::from_existing(
            "old_alias",
            config.profiles.get("old_alias").expect("existing"),
        );
        editor.alias = "new_alias".to_string();
        let alias = save_profile_editor(&mut config, &editor).expect("save");
        assert_eq!(alias, "new_alias");
        assert!(config.profiles.contains_key("new_alias"));
        assert!(!config.profiles.contains_key("old_alias"));
    }

    #[test]
    fn editor_builds_forward_profile() {
        let mut editor = ProfileEditor::for_new("test".to_string());
        editor.kind = ProfileKind::TcpForward;
        editor.forward_via_kind = ViaKind::TcpDirect;
        editor.forward_via_host = "192.168.10.23".to_string();
        editor.forward_via_port = "5555".to_string();
        editor.forward_remote_port = "6668".to_string();

        let profile = build_profile_from_editor(&editor).expect("profile");
        assert!(matches!(
            profile,
            DeviceProfile::TcpForward {
                remote_port: 6668,
                ..
            }
        ));
    }
}
