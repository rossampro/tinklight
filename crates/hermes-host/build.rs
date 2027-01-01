use std::path::Path;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=TINKLIGHT_GIT_SHA");

    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| ".".to_string());
    let repo_root = Path::new(&manifest_dir).join("..").join("..");

    let git_dir = repo_root.join(".git");
    if git_dir.is_dir() {
        let head_path = git_dir.join("HEAD");
        if head_path.is_file() {
            println!("cargo:rerun-if-changed={}", head_path.display());
            if let Ok(head) = std::fs::read_to_string(&head_path)
                && let Some(ref_name) = head.trim().strip_prefix("ref: ")
            {
                let ref_path = git_dir.join(ref_name.trim());
                if ref_path.is_file() {
                    println!("cargo:rerun-if-changed={}", ref_path.display());
                }
            }
        }
        let packed_refs = git_dir.join("packed-refs");
        if packed_refs.is_file() {
            println!("cargo:rerun-if-changed={}", packed_refs.display());
        }
    }

    let sha = std::env::var("TINKLIGHT_GIT_SHA")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            Command::new("git")
                .args(["rev-parse", "--short", "HEAD"])
                .current_dir(&repo_root)
                .output()
                .ok()
                .filter(|o| o.status.success())
                .and_then(|o| String::from_utf8(o.stdout).ok())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_else(|| "unknown".to_string());

    println!("cargo:rustc-env=TINKLIGHT_GIT_SHA={sha}");
}
