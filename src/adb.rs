use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use anyhow::{Context, Result, bail};

#[derive(Debug, Clone)]
pub struct Adb {
    path: PathBuf,
}

impl Adb {
    pub fn new<P: AsRef<Path>>(path: P) -> Self {
        Self {
            path: path.as_ref().to_path_buf(),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn run<I, S>(&self, args: I) -> Result<Output>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let output = Command::new(&self.path)
            .args(args)
            .output()
            .with_context(|| format!("failed to run adb at {}", self.path.display()))?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            bail!("adb command failed: {}", stderr.trim());
        }

        Ok(output)
    }

    pub fn run_stdout<I, S>(&self, args: I) -> Result<String>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let output = self.run(args)?;
        let stdout = String::from_utf8(output.stdout).context("adb output is not valid UTF-8")?;
        Ok(stdout)
    }

    pub fn connect(&self, endpoint: &str) -> Result<()> {
        let _ = self.run(["connect", endpoint])?;
        Ok(())
    }

    pub fn disconnect(&self, endpoint: &str) -> Result<()> {
        let _ = self.run(["disconnect", endpoint])?;
        Ok(())
    }
}
