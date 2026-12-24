use std::path::{Path, PathBuf};
use std::process::Command;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitChangedFile {
    pub path: String,
    pub index_status: char,
    pub worktree_status: char,
}

impl GitChangedFile {
    pub fn is_staged(&self) -> bool {
        !matches!(self.index_status, ' ' | '?')
    }

    pub fn is_unstaged(&self) -> bool {
        self.worktree_status != ' '
    }

    pub fn badge(&self) -> char {
        if self.index_status == '?' || self.worktree_status == '?' {
            '?'
        } else if self.index_status != ' ' {
            self.index_status
        } else {
            self.worktree_status
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitWorktree {
    pub path: String,
    pub branch: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct GitReviewSnapshot {
    pub repo_root: PathBuf,
    pub branch: String,
    pub files: Vec<GitChangedFile>,
    pub worktrees: Vec<GitWorktree>,
}

fn run_git(repo: &Path, args: &[&str]) -> Result<String, String> {
    let mut cmd = Command::new("git");
    cmd.args(args).current_dir(repo);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let out = cmd.output().map_err(|e| format!("git failed: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            format!("git exited {}", out.status)
        } else {
            stderr
        });
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

pub fn git_root(start: &Path) -> Option<PathBuf> {
    let out = run_git(start, &["rev-parse", "--show-toplevel"]).ok()?;
    let trimmed = out.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(PathBuf::from(trimmed))
    }
}

pub fn parse_porcelain_status(output: &str) -> (String, Vec<GitChangedFile>) {
    let mut branch = "HEAD".to_string();
    let mut files = Vec::new();
    for line in output.lines() {
        if let Some(rest) = line.strip_prefix("## ") {
            branch = rest
                .split("...")
                .next()
                .unwrap_or("HEAD")
                .trim()
                .to_string();
            continue;
        }
        if line.len() < 4 {
            continue;
        }
        let mut chars = line.chars();
        let x = chars.next().unwrap_or(' ');
        let y = chars.next().unwrap_or(' ');
        let path_part = line[3..].trim();
        let path = path_part
            .rsplit(" -> ")
            .next()
            .unwrap_or(path_part)
            .to_string();
        files.push(GitChangedFile {
            path,
            index_status: x,
            worktree_status: y,
        });
    }
    (branch, files)
}

pub fn parse_worktrees(output: &str) -> Vec<GitWorktree> {
    let mut out = Vec::new();
    let mut cur_path: Option<String> = None;
    let mut cur_branch: Option<String> = None;
    for line in output.lines() {
        if let Some(p) = line.strip_prefix("worktree ") {
            if let Some(prev) = cur_path.take() {
                out.push(GitWorktree {
                    path: prev,
                    branch: cur_branch.take(),
                });
            }
            cur_path = Some(p.trim().to_string());
        } else if let Some(b) = line.strip_prefix("branch ") {
            cur_branch = Some(
                b.trim()
                    .strip_prefix("refs/heads/")
                    .unwrap_or(b.trim())
                    .to_string(),
            );
        } else if line.trim().is_empty()
            && let Some(prev) = cur_path.take()
        {
            out.push(GitWorktree {
                path: prev,
                branch: cur_branch.take(),
            });
        }
    }
    if let Some(prev) = cur_path {
        out.push(GitWorktree {
            path: prev,
            branch: cur_branch,
        });
    }
    out
}

pub fn git_status(repo: &Path) -> Result<GitReviewSnapshot, String> {
    let root = git_root(repo).ok_or_else(|| "Not a git repository".to_string())?;
    let status_raw = run_git(&root, &["status", "--porcelain=v1", "-b"])?;
    let (branch, files) = parse_porcelain_status(&status_raw);
    let wt_raw = run_git(&root, &["worktree", "list", "--porcelain"]).unwrap_or_default();
    let worktrees = parse_worktrees(&wt_raw);
    Ok(GitReviewSnapshot {
        repo_root: root,
        branch,
        files,
        worktrees,
    })
}

pub fn git_file_diff(repo: &Path, file: &str, staged: bool) -> Result<String, String> {
    let args = if staged {
        vec!["diff", "--cached", "--", file]
    } else {
        vec!["diff", "--", file]
    };
    let diff = run_git(repo, &args)?;
    if diff.trim().is_empty() {
        Ok(format!("No textual diff for {file} (untracked or empty)."))
    } else {
        Ok(diff)
    }
}

pub fn git_stage(repo: &Path, file: &str) -> Result<(), String> {
    run_git(repo, &["add", "--", file]).map(|_| ())
}

pub fn git_unstage(repo: &Path, file: &str) -> Result<(), String> {
    run_git(repo, &["reset", "HEAD", "--", file]).map(|_| ())
}

pub fn git_revert(repo: &Path, file: &str) -> Result<(), String> {
    run_git(repo, &["checkout", "--", file]).map(|_| ())
}

pub fn git_commit(repo: &Path, message: &str) -> Result<String, String> {
    let msg = message.trim();
    if msg.is_empty() {
        return Err("Commit message is empty".to_string());
    }
    run_git(repo, &["commit", "-m", msg])
}

pub fn git_push(repo: &Path) -> Result<String, String> {
    run_git(repo, &["push"])
}
