//! g4u-core — Git 引擎适配层。
//!
//! M0 先落地三引擎中的 **系统 git CLI** 实现（ADR-2 的兜底路径）：语义 100% 与命令行
//! 一致，且能覆盖 hooks / credential / config 等长尾。gitoxide（读）与 git2（写）的
//! 实现后续在同一 `GitRead` / `GitWrite` trait 后替换，ops 层与前端零改动。
//!
//! shortcut: M0 只实现 CLI 引擎；读路径性能达标（gix）在 M0 性能门之后接入。

use std::cell::RefCell;
use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use g4u_model::{
    suggest, BackupRef, BranchInfo, BranchListing, ChangeKind, CommandTrace, CommitDetail,
    CommitSummary, ConflictCheck, ConflictEntry, ConflictKind, ConflictSides, ConflictSummaries,
    DiffHunk, DiffLine, DiffLineKind, EolFile, EolReport, ErrorKind, FileDiff, FileStat, G4uError,
    HeadKind, HeadState, IgnoreMatch, MergeOutcome, MidState, ObjectStats, Oid, PullStrategy,
    ReflogEntry, RemoteInfo, RepoStats, RepoStatus, Risk, SideSummary, StatusEntry, TagInfo,
    UpstreamInfo,
};

thread_local! {
    /// 只有用户操作包装层开启时才收集命令；后台轮询、自动 Fetch 不进来。
    static COMMAND_CAPTURE: RefCell<Option<Vec<CommandTrace>>> = const { RefCell::new(None) };
}

/// 开始收集当前线程执行的 git 命令。由 IPC 的“用户操作”包装层调用。
pub fn begin_command_capture() {
    COMMAND_CAPTURE.with(|capture| *capture.borrow_mut() = Some(Vec::new()));
}

/// 结束收集并返回本次操作执行过的命令。
pub fn finish_command_capture() -> Vec<CommandTrace> {
    COMMAND_CAPTURE
        .with(|capture| capture.borrow_mut().take())
        .unwrap_or_default()
}

fn record_command(
    workdir: Option<&Path>,
    args: &[&str],
    started: Instant,
    out: &Output,
    with_config: bool,
) {
    COMMAND_CAPTURE.with(|capture| {
        if let Some(commands) = capture.borrow_mut().as_mut() {
            commands.push(CommandTrace {
                command: command_line(workdir, args, with_config),
                success: out.status.success(),
                exit_code: out.status.code(),
                duration_ms: started.elapsed().as_millis() as u64,
            });
        }
    });
}

fn command_line(workdir: Option<&Path>, args: &[&str], with_config: bool) -> String {
    let mut parts = vec!["git".to_string()];
    if let Some(dir) = workdir {
        parts.push("-C".into());
        parts.push(quote_arg(&dir.to_string_lossy()));
    }
    if with_config {
        parts.push("-c".into());
        parts.push("core.quotepath=false".into());
    }
    for arg in args {
        parts.push(quote_arg(&redact_url(arg)));
    }
    parts.join(" ")
}

/// 地址里可能带 token；日志只保留 scheme 与主机部分。
fn redact_url(value: &str) -> String {
    let Some(scheme_end) = value.find("://") else {
        return value.to_string();
    };
    let authority_start = scheme_end + 3;
    let rest = &value[authority_start..];
    let Some(at) = rest.find('@') else {
        return value.to_string();
    };
    let path_start = rest.find('/').unwrap_or(rest.len());
    if at >= path_start {
        return value.to_string();
    }
    format!("{}***@{}", &value[..authority_start], &rest[at + 1..])
}

fn quote_arg(value: &str) -> String {
    let safe = !value.is_empty()
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || "-_./:=@+".contains(ch));
    if safe {
        return value.to_string();
    }
    format!("\"{}\"", value.replace('"', "\\\""))
}

// ---------------------------------------------------------------------------
// Trait 边界（03-9）
// ---------------------------------------------------------------------------

pub trait GitRead: Send + Sync {
    fn status(&self) -> Result<RepoStatus, G4uError>;
    fn log(&self, limit: usize) -> Result<Vec<CommitSummary>, G4uError>;
    fn branches(&self) -> Result<BranchListing, G4uError>;
    /// 某个分支/标签指向的提交中的全部文件路径。
    fn tree_files(&self, revision: &str) -> Result<Vec<String>, G4uError>;
    fn diff(&self, path: &str, staged: bool) -> Result<FileDiff, G4uError>;
    /// 读取某个版本的文件内容；`revision` 为空表示暂存区，不存在返回 None。
    fn file_at(&self, revision: &str, path: &str) -> Result<Option<Vec<u8>>, G4uError>;
    fn commit_detail(&self, oid: &str) -> Result<CommitDetail, G4uError>;
    fn conflict_entries(&self) -> Result<Vec<ConflictEntry>, G4uError>;
    fn conflict_sides(&self, path: &str) -> Result<ConflictSides, G4uError>;
    fn conflict_check(&self) -> Result<ConflictCheck, G4uError>;
}

pub trait GitWrite: Send + Sync {
    fn stage(&self, paths: &[String]) -> Result<(), G4uError>;
    fn unstage(&self, paths: &[String]) -> Result<(), G4uError>;
    fn commit(&self, message: &str, amend: bool, run_hooks: bool) -> Result<Oid, G4uError>;
    fn checkout_branch(&self, name: &str) -> Result<(), G4uError>;
    fn create_branch(
        &self,
        name: &str,
        start: Option<&str>,
        checkout: bool,
    ) -> Result<(), G4uError>;
    fn merge_branch(&self, branch: &str) -> Result<MergeOutcome, G4uError>;
    fn merge_continue(&self, message: &str) -> Result<Oid, G4uError>;
    fn merge_abort(&self) -> Result<(), G4uError>;
    /// rebase / cherry-pick / revert 三族共用的「继续」（提交信息沿用原信息）。
    fn rebase_continue(&self) -> Result<(), G4uError>;
    /// rebase / cherry-pick / revert / bisect 族共用的「放弃，回到操作前」。
    fn rebase_abort(&self) -> Result<(), G4uError>;
    fn resolve_take(&self, path: &str, side: ConflictSide) -> Result<(), G4uError>;
    fn resolve_with_content(&self, path: &str, content: &str) -> Result<(), G4uError>;
    fn resolve_delete(&self, path: &str) -> Result<(), G4uError>;
    fn fetch(
        &self,
        remote: Option<&str>,
        credential: Option<&AskpassCredential>,
        proxy: Option<&str>,
    ) -> Result<String, G4uError>;
    fn pull(
        &self,
        strategy: PullStrategy,
        credential: Option<&AskpassCredential>,
        proxy: Option<&str>,
    ) -> Result<(), G4uError>;
    fn push(
        &self,
        remote: &str,
        branch: &str,
        set_upstream: bool,
        credential: Option<&AskpassCredential>,
        proxy: Option<&str>,
    ) -> Result<(), G4uError>;
}

/// 冲突解决取哪一侧。rebase 语义下 ours/theirs 与"我的/对方的"相反，由 ops 层映射。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictSide {
    Ours,
    Theirs,
}

/// 通过 askpass 注入的一次性凭据；不写入 git 配置或磁盘。
#[derive(Debug, Clone)]
pub struct AskpassCredential {
    pub username: String,
    pub password: String,
}

// ---------------------------------------------------------------------------
// SystemGit
// ---------------------------------------------------------------------------

/// git 是控制台程序：GUI 进程直接 spawn 时，Windows 每次调用都会闪一个命令行窗口。
fn git_command() -> Command {
    let mut cmd = Command::new("git");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd
}

/// 系统 git 版本（用于设置页「关于」；不依赖仓库）。
pub fn git_version() -> String {
    git_command()
        .arg("--version")
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|out| {
            let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
            text.strip_prefix("git version ")
                .unwrap_or(&text)
                .to_string()
        })
        .unwrap_or_else(|| "未找到 git".to_string())
}

/// 从 URL 克隆到一个尚不存在（或为空）的目录；不需要先打开仓库。
pub fn clone_repo(
    url: &str,
    dest: &Path,
    credential: Option<&AskpassCredential>,
    proxy: Option<&str>,
) -> Result<(), G4uError> {
    let mut cmd = git_command();
    cmd.args(["-c", "core.quotepath=false", "clone", "--", url]);
    cmd.arg(dest);
    cmd.env("GIT_TERMINAL_PROMPT", "0");
    #[cfg(not(windows))]
    cmd.env("LC_ALL", "C");
    apply_credential(&mut cmd, credential);
    apply_proxy(&mut cmd, proxy);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let started = Instant::now();
    let out = cmd
        .spawn()
        .map_err(|err| {
            if err.kind() == std::io::ErrorKind::NotFound {
                G4uError::new(ErrorKind::GitNotFound, "未找到系统 git。")
            } else {
                G4uError::internal(format!("无法启动 git: {err}"))
            }
        })?
        .wait_with_output()
        .map_err(|err| G4uError::internal(format!("等待 git 结束失败: {err}")))?;
    let dest_text = dest.display().to_string();
    record_command(
        None,
        &["-c", "core.quotepath=false", "clone", "--", url, &dest_text],
        started,
        &out,
        false,
    );
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(classify_failure(&stderr).with_cli(format!(
            "git clone {} {}",
            url,
            dest.display()
        )));
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct SystemGit {
    /// 工作区根（bare 仓库时为 git dir）。
    pub workdir: PathBuf,
    pub git_dir: PathBuf,
    pub is_bare: bool,
}

impl SystemGit {
    /// 从任意目录（含子目录）定位仓库。
    pub fn discover(path: &Path) -> Result<Self, G4uError> {
        if !path.is_dir() {
            return Err(not_a_repo(path, "目录不存在或不是文件夹"));
        }

        let probe = |args: &[&str]| -> Option<String> {
            let started = Instant::now();
            let out = git_command().arg("-C").arg(path).args(args).output().ok()?;
            record_command(Some(path), args, started, &out, false);
            out.status
                .success()
                .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
        };

        if probe(&["--version"]).is_none() {
            return Err(G4uError::new(
                ErrorKind::GitNotFound,
                "未找到系统 git。Git4U 需要 git ≥ 2.34（用于网络、hooks 与兼容兜底）。",
            )
            .with_suggestions(vec![suggest(
                "安装 Git 后重新打开",
                Risk::Safe,
                "app.retry",
            )]));
        }

        let is_bare = probe(&["rev-parse", "--is-bare-repository"]).as_deref() == Some("true");
        let root = if is_bare {
            probe(&["rev-parse", "--absolute-git-dir"])
        } else {
            probe(&["rev-parse", "--show-toplevel"])
        };
        let Some(root) = root else {
            return Err(not_a_repo(path, "这里不是 Git 仓库（未找到 .git）"));
        };
        let git_dir = probe(&["rev-parse", "--absolute-git-dir"])
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(&root).join(".git"));

        Ok(Self {
            workdir: PathBuf::from(root),
            git_dir,
            is_bare,
        })
    }

    pub fn name(&self) -> String {
        self.workdir
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.workdir.to_string_lossy().into_owned())
    }

    /// 仪表盘统计。任何子项失败都退化为 0/None，不阻断仓库列表。
    pub fn stats(&self) -> RepoStats {
        let refs = self
            .run_opt(&[
                "for-each-ref",
                "--format=%(refname)",
                "refs/heads",
                "refs/tags",
            ])
            .unwrap_or_default();
        let branch_count = refs
            .lines()
            .filter(|line| line.starts_with("refs/heads/"))
            .count();
        let tag_count = refs
            .lines()
            .filter(|line| line.starts_with("refs/tags/"))
            .count();

        let last = self
            .run_opt(&["log", "-1", "--format=%ct%x00%s", "HEAD"])
            .and_then(|raw| {
                let (at, summary) = raw.split_once('\0')?;
                Some((at.trim().parse::<i64>().ok()?, summary.to_string()))
            });

        RepoStats {
            size_bytes: dir_size(&self.git_dir),
            commit_count: self
                .run_opt(&["rev-list", "--count", "HEAD"])
                .and_then(|raw| raw.trim().parse().ok())
                .unwrap_or(0),
            branch_count,
            tag_count,
            last_commit_at: last.as_ref().map(|(at, _)| *at),
            last_commit_summary: last.map(|(_, summary)| summary),
        }
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut cmd = git_command();
        cmd.arg("-C").arg(&self.workdir);
        cmd.args(["-c", "core.quotepath=false"]);
        cmd.args(args);
        cmd.env("GIT_TERMINAL_PROMPT", "0");
        #[cfg(not(windows))]
        cmd.env("LC_ALL", "C");
        cmd
    }

    fn execute(&self, args: &[&str], stdin: Option<&str>) -> Result<Output, G4uError> {
        self.execute_with_network(args, stdin, None, None)
    }

    fn execute_with_network(
        &self,
        args: &[&str],
        stdin: Option<&str>,
        credential: Option<&AskpassCredential>,
        proxy: Option<&str>,
    ) -> Result<Output, G4uError> {
        self.execute_with_network_opts(args, stdin, credential, proxy, false)
    }

    fn execute_with_network_opts(
        &self,
        args: &[&str],
        stdin: Option<&str>,
        credential: Option<&AskpassCredential>,
        proxy: Option<&str>,
        force_basic_auth: bool,
    ) -> Result<Output, G4uError> {
        let mut cmd = self.command(args);
        apply_credential(&mut cmd, credential);
        if force_basic_auth {
            apply_basic_auth(&mut cmd, credential);
        }
        apply_proxy(&mut cmd, proxy);
        cmd.stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        });
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());

        let mut child = cmd.spawn().map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                G4uError::new(ErrorKind::GitNotFound, "未找到系统 git。")
            } else {
                G4uError::internal(format!("无法启动 git: {e}"))
            }
        })?;
        if let Some(input) = stdin {
            if let Some(mut pipe) = child.stdin.take() {
                pipe.write_all(input.as_bytes())
                    .map_err(|e| G4uError::internal(format!("写入 git 标准输入失败: {e}")))?;
            }
        }
        let started = Instant::now();
        let out = child
            .wait_with_output()
            .map_err(|e| G4uError::internal(format!("等待 git 结束失败: {e}")))?;
        record_command(Some(&self.workdir), args, started, &out, true);
        Ok(out)
    }

    fn run(&self, args: &[&str]) -> Result<String, G4uError> {
        let out = self.execute(args, None)?;
        if !out.status.success() {
            return Err(self.failure(args, &out));
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    /// 允许 `git` 用退出码 1 表示“没有结果”（如 check-ignore / config --get）。
    fn run_optional(&self, args: &[&str]) -> Result<Option<String>, G4uError> {
        let out = self.execute(args, None)?;
        match out.status.code() {
            Some(0) => Ok(Some(
                String::from_utf8_lossy(&out.stdout).trim().to_string(),
            )),
            Some(1) => Ok(None),
            _ => Err(self.failure(args, &out)),
        }
    }

    fn run_with_stdin(&self, args: &[&str], input: &str) -> Result<String, G4uError> {
        let out = self.execute(args, Some(input))?;
        if !out.status.success() {
            return Err(self.failure(args, &out));
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    fn run_with_credential(
        &self,
        args: &[&str],
        credential: Option<&AskpassCredential>,
        proxy: Option<&str>,
    ) -> Result<String, G4uError> {
        self.run_with_credential_opts(args, credential, proxy, false)
    }

    fn run_with_credential_opts(
        &self,
        args: &[&str],
        credential: Option<&AskpassCredential>,
        proxy: Option<&str>,
        force_basic_auth: bool,
    ) -> Result<String, G4uError> {
        let out =
            self.execute_with_network_opts(args, None, credential, proxy, force_basic_auth)?;
        if !out.status.success() {
            return Err(self.failure(args, &out));
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    /// 只读探测远端认证；用于设置页「验证连接」。
    pub fn ls_remote(
        &self,
        url: &str,
        credential: Option<&AskpassCredential>,
        proxy: Option<&str>,
    ) -> Result<String, G4uError> {
        // 公共仓库不认证也能读，普通 ls-remote 不会真正验证 token。
        // 显式预置 Basic 头，错误的 token 才会拿到 401，验证结果才有意义。
        self.run_with_credential_opts(
            &["ls-remote", "--heads", url],
            credential,
            proxy,
            credential.is_some(),
        )
    }

    /// 已跟踪 + 未跟踪（排除忽略）的工作区文件，按路径排序。
    pub fn list_files(&self) -> Result<Vec<String>, G4uError> {
        let raw = self.run_bytes(&[
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ])?;
        let mut files: Vec<String> = raw
            .split(|byte| *byte == 0)
            .filter(|chunk| !chunk.is_empty())
            .map(|chunk| String::from_utf8_lossy(chunk).into_owned())
            .collect();
        files.sort();
        files.dedup();
        Ok(files)
    }

    /// 解释某个路径由哪条 ignore 规则命中；未命中返回 None。
    pub fn check_ignore(&self, path: &str) -> Result<Option<IgnoreMatch>, G4uError> {
        let Some(line) = self.run_optional(&["check-ignore", "-v", "--", path])? else {
            return Ok(None);
        };
        let Some((meta, _)) = line.split_once('\t') else {
            return Ok(None);
        };
        let mut parts = meta.rsplitn(3, ':');
        let pattern = parts.next().unwrap_or("").to_string();
        let line_no = parts
            .next()
            .and_then(|value| value.parse().ok())
            .unwrap_or(0);
        let source = parts.next().unwrap_or("").to_string();
        Ok(Some(IgnoreMatch {
            source,
            line: line_no,
            pattern,
        }))
    }

    /// 工作区文件的 EOL 概览；只保留 mixed 文件明细（最多 200 条）。
    pub fn eol_report(&self) -> Result<EolReport, G4uError> {
        let raw = self.run(&["ls-files", "--eol"])?;
        let mut report = EolReport {
            total: 0,
            lf: 0,
            crlf: 0,
            mixed: 0,
            files: Vec::new(),
        };
        for line in raw.lines() {
            let Some((meta, path)) = line.rsplit_once('\t') else {
                continue;
            };
            let mut parts = meta.split_whitespace();
            let index = parts
                .next()
                .unwrap_or("")
                .trim_start_matches("i/")
                .to_string();
            let worktree = parts
                .next()
                .unwrap_or("")
                .trim_start_matches("w/")
                .to_string();
            let attr = parts
                .next()
                .unwrap_or("")
                .trim_start_matches("attr/")
                .to_string();
            report.total += 1;
            let mixed = index == "mixed" || worktree == "mixed";
            if mixed {
                report.mixed += 1;
                if report.files.len() < 200 {
                    report.files.push(EolFile {
                        path: path.to_string(),
                        index,
                        worktree,
                        attr,
                    });
                }
                continue;
            }
            match worktree.as_str() {
                "lf" => report.lf += 1,
                "crlf" => report.crlf += 1,
                _ => {}
            }
        }
        Ok(report)
    }

    /// `git count-objects -v` 的可视化摘要（size 单位为 KiB）。
    pub fn object_stats(&self) -> Result<ObjectStats, G4uError> {
        let raw = self.run(&["count-objects", "-v"])?;
        let mut stats = ObjectStats::default();
        for line in raw.lines() {
            let Some((key, value)) = line.split_once(':') else {
                continue;
            };
            let number = value.trim().parse::<u64>().unwrap_or(0);
            match key.trim() {
                "count" => stats.count = number,
                "size" => stats.size_kb = number,
                "in-pack" => stats.in_pack = number,
                "size-pack" => stats.size_pack_kb = number,
                "packs" => stats.packs = number,
                "prune-packable" => stats.prune_packable = number,
                "garbage" => stats.garbage = number,
                "size-garbage" => stats.size_garbage_kb = number,
                _ => {}
            }
        }
        Ok(stats)
    }

    /// 所有引用的 reflog（含 HEAD），用于误删/误 reset 的恢复线索。
    pub fn reflog(&self, limit: usize) -> Result<Vec<ReflogEntry>, G4uError> {
        let limit = limit.clamp(1, 500).to_string();
        let raw = self.run(&[
            "reflog",
            "--all",
            "--date=unix",
            "--format=%H%x00%gd%x00%gs%x00%ct",
            "-n",
            &limit,
        ])?;
        let mut entries = Vec::new();
        for line in raw.lines() {
            let fields: Vec<&str> = line.split('\0').collect();
            if fields.len() < 4 {
                continue;
            }
            entries.push(ReflogEntry {
                oid: fields[0].to_string(),
                selector: fields[1].to_string(),
                subject: fields[2].to_string(),
                at: fields[3].parse().unwrap_or(0),
            });
        }
        Ok(entries)
    }

    pub fn config_get(&self, key: &str) -> Result<Option<String>, G4uError> {
        self.run_optional(&["config", "--get", key])
    }

    /// 只做连通性检查，输出警告/错误文本；不修复、不删除对象。
    pub fn fsck(&self) -> Result<String, G4uError> {
        let out = self.execute(&["fsck", "--connectivity-only", "--no-progress"], None)?;
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Ok(match (stdout.is_empty(), stderr.is_empty()) {
            (false, false) => format!("{stdout}\n{stderr}"),
            (false, true) => stdout,
            (true, false) => stderr,
            (true, true) => String::new(),
        })
    }

    /// `refs/git4u/backup/*` 下的恢复点，按引用名（时间戳）排序。
    pub fn backup_refs(&self) -> Result<Vec<BackupRef>, G4uError> {
        let raw = self.run(&[
            "for-each-ref",
            "--format=%(refname)%00%(objectname)",
            "refs/git4u/backup/",
        ])?;
        let mut refs = Vec::new();
        for line in raw.lines() {
            let mut parts = line.split('\0');
            let (Some(name), Some(oid)) = (parts.next(), parts.next()) else {
                continue;
            };
            if name.is_empty() || oid.is_empty() {
                continue;
            }
            refs.push(BackupRef {
                name: name.to_string(),
                oid: oid.to_string(),
            });
        }
        Ok(refs)
    }

    /// 清理超过保留期的备份引用；`days = 0` 时永不清理。
    pub fn cleanup_backup_refs(&self, days: u32) -> Result<usize, G4uError> {
        if days == 0 {
            return Ok(0);
        }
        let cutoff = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or(0)
            .saturating_sub(days as u64 * 86_400);
        let raw = self.run(&["for-each-ref", "--format=%(refname)", "refs/git4u/backup/"])?;
        let mut deletes = String::new();
        let mut count = 0;
        for name in raw.lines() {
            let Some(timestamp) = parse_backup_timestamp(name) else {
                continue;
            };
            if timestamp < cutoff {
                deletes.push_str(&format!("delete {name}\n"));
                count += 1;
            }
        }
        if count > 0 {
            self.run_with_stdin(&["update-ref", "--stdin"], &deletes)?;
        }
        Ok(count)
    }

    /// 非零退出是可接受结果的探测（如 symbolic-ref 在 detached HEAD 时）。
    fn run_opt(&self, args: &[&str]) -> Option<String> {
        let out = self.execute(args, None).ok()?;
        if !out.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if text.is_empty() {
            None
        } else {
            Some(text)
        }
    }

    fn run_bytes(&self, args: &[&str]) -> Result<Vec<u8>, G4uError> {
        let out = self.execute(args, None)?;
        if !out.status.success() {
            return Err(self.failure(args, &out));
        }
        Ok(out.stdout)
    }

    fn failure(&self, args: &[&str], out: &Output) -> G4uError {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let cli = format!(
            "git -C {} {}",
            self.workdir.to_string_lossy(),
            args.join(" ")
        );
        classify_failure(&stderr).with_cli(cli)
    }

    // -----------------------------------------------------------------------
    // 读
    // -----------------------------------------------------------------------

    pub fn head(&self) -> Result<HeadState, G4uError> {
        let branch = self.run_opt(&["symbolic-ref", "--quiet", "--short", "HEAD"]);
        let oid = self.run_opt(&["rev-parse", "--verify", "--quiet", "HEAD"]);
        Ok(match (branch, oid) {
            (Some(branch), Some(oid)) => HeadState {
                kind: HeadKind::Branch,
                branch: Some(branch),
                oid: Some(oid),
            },
            (Some(branch), None) => HeadState {
                kind: HeadKind::Unborn,
                branch: Some(branch),
                oid: None,
            },
            (None, Some(oid)) => HeadState {
                kind: HeadKind::Detached,
                branch: None,
                oid: Some(oid),
            },
            (None, None) => HeadState {
                kind: HeadKind::Unborn,
                branch: None,
                oid: None,
            },
        })
    }

    pub fn upstream(&self, branch: &str) -> Option<UpstreamInfo> {
        let range = format!("{branch}@{{upstream}}");
        let name = self.run_opt(&["rev-parse", "--abbrev-ref", "--symbolic-full-name", &range])?;

        let track = self
            .run_opt(&[
                "for-each-ref",
                "--format=%(upstream:track)",
                &format!("refs/heads/{branch}"),
            ])
            .unwrap_or_default();

        let (ahead, behind, gone) = parse_track(&track);
        Some(UpstreamInfo {
            name,
            ahead,
            behind,
            gone,
        })
    }

    pub fn remotes(&self) -> Result<Vec<RemoteInfo>, G4uError> {
        let raw = self.run(&["remote", "-v"])?;
        let mut remotes: Vec<RemoteInfo> = Vec::new();
        for line in raw.lines() {
            let mut parts = line.split_whitespace();
            let Some(name) = parts.next() else { continue };
            let Some(url) = parts.next() else { continue };
            if parts.next() != Some("(fetch)") {
                continue;
            }
            if !remotes.iter().any(|remote| remote.name == name) {
                remotes.push(RemoteInfo {
                    name: name.to_string(),
                    url: url.to_string(),
                });
            }
        }
        Ok(remotes)
    }

    pub fn range_files(&self, range: &str) -> Result<Vec<String>, G4uError> {
        let raw = self.run_bytes(&["diff", "--name-only", "-z", range, "--"])?;
        Ok(raw
            .split(|byte| *byte == 0)
            .filter(|chunk| !chunk.is_empty())
            .map(|chunk| String::from_utf8_lossy(chunk).into_owned())
            .collect())
    }

    pub fn range_diff(&self, range: &str) -> Result<String, G4uError> {
        self.run(&["diff", "--unified=0", "--no-color", range, "--"])
    }

    /// 首次 push 没有 upstream 时，只扫描最新提交（shortcut: 不遍历全部历史）。
    pub fn head_diff(&self) -> Result<String, G4uError> {
        self.run(&["show", "--format=", "--unified=0", "--no-color", "HEAD"])
    }

    pub fn mid_state(&self) -> Option<MidState> {
        let has = |name: &str| self.git_dir.join(name).exists();
        if has("MERGE_HEAD") {
            Some(MidState::Merge)
        } else if has("rebase-merge") || has("rebase-apply") {
            Some(MidState::Rebase)
        } else if has("CHERRY_PICK_HEAD") {
            Some(MidState::CherryPick)
        } else if has("REVERT_HEAD") {
            Some(MidState::Revert)
        } else if has("BISECT_LOG") {
            Some(MidState::Bisect)
        } else {
            None
        }
    }

    /// 冲突路径（`git ls-files -u` 去重排序）。
    fn conflict_paths(&self) -> Result<Vec<String>, G4uError> {
        let mut paths: Vec<String> = self.conflict_stage_map()?.into_keys().collect();
        paths.sort();
        Ok(paths)
    }

    /// `git ls-files -u` 解析为 path → (stage → (oid, mode))。
    fn conflict_stage_map(
        &self,
    ) -> Result<
        std::collections::BTreeMap<String, std::collections::BTreeMap<u8, (String, String)>>,
        G4uError,
    > {
        let raw = self.run_bytes(&["ls-files", "-u", "-z"])?;
        let mut map: std::collections::BTreeMap<
            String,
            std::collections::BTreeMap<u8, (String, String)>,
        > = std::collections::BTreeMap::new();
        for record in raw.split(|b| *b == 0) {
            if record.is_empty() {
                continue;
            }
            let text = String::from_utf8_lossy(record);
            let Some((meta, path)) = text.split_once('\t') else {
                continue;
            };
            let mut parts = meta.split_whitespace();
            let (Some(mode), Some(oid), Some(stage)) = (parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            let Ok(stage) = stage.parse::<u8>() else {
                continue;
            };
            map.entry(path.to_string())
                .or_default()
                .insert(stage, (oid.to_string(), mode.to_string()));
        }
        Ok(map)
    }

    /// 冲突"对方"侧（MERGE_HEAD / 被摘取的提交等）的作者；
    /// merge 引入多个远端提交时返回 None（UI 显示通用文案）。
    pub fn theirs_author(&self) -> Option<String> {
        let (oid, countable) = if let Some(oid) = self.run_opt(&["rev-parse", "MERGE_HEAD"]) {
            (oid, true)
        } else if let Some(oid) = self.run_opt(&["rev-parse", "CHERRY_PICK_HEAD"]) {
            (oid, false)
        } else if let Some(oid) = self.run_opt(&["rev-parse", "REVERT_HEAD"]) {
            (oid, false)
        } else if let Some(oid) = self.run_opt(&["rev-parse", "REBASE_HEAD"]) {
            (oid, false)
        } else {
            return None;
        };
        if countable {
            let count = self
                .run_opt(&["rev-list", "--count", &format!("HEAD..{oid}")])
                .and_then(|raw| raw.trim().parse::<u32>().ok())
                .unwrap_or(1);
            if count > 1 {
                return None;
            }
        }
        self.run_opt(&["log", "-1", "--format=%an", &oid])
    }

    /// blob 的行数（无换行结尾也算一行）；用于没有共同祖先时的增删行数估算。
    fn blob_lines(&self, oid: &str) -> u32 {
        let Ok(bytes) = self.run_bytes(&["cat-file", "blob", oid]) else {
            return 0;
        };
        if bytes.is_empty() {
            return 0;
        }
        let mut lines = bytes.iter().filter(|b| **b == b'\n').count() as u32;
        if bytes.last() != Some(&b'\n') {
            lines += 1;
        }
        lines
    }

    /// base → side 的增删行数；无 base 时一侧为整文件行数。
    fn blob_numstat(&self, base: Option<&str>, side: Option<&str>) -> (u32, u32) {
        match (base, side) {
            (Some(base), Some(side)) => {
                let Ok(raw) = self.run(&["diff", "--numstat", "--no-color", base, side]) else {
                    return (0, 0);
                };
                let mut fields = raw.lines().next().unwrap_or_default().split('\t');
                let add = fields.next().and_then(|v| v.parse().ok()).unwrap_or(0);
                let del = fields.next().and_then(|v| v.parse().ok()).unwrap_or(0);
                (add, del)
            }
            (None, Some(side)) => (self.blob_lines(side), 0),
            (Some(base), None) => (0, self.blob_lines(base)),
            (None, None) => (0, 0),
        }
    }

    /// blob 是否是二进制 / 非 UTF-8（不能进文本编辑器）。
    fn blob_is_opaque(&self, oid: &str) -> bool {
        match self.run_bytes(&["cat-file", "blob", oid]) {
            Ok(bytes) => is_opaque(&bytes),
            Err(_) => true,
        }
    }

    fn numstat(&self, args: &[&str]) -> Result<Vec<(String, u32, u32)>, G4uError> {
        let raw = self.run_bytes(args)?;
        let mut result = Vec::new();
        let chunks: Vec<&[u8]> = raw.split(|b| *b == 0).collect();
        let mut i = 0;
        while i < chunks.len() {
            let chunk = chunks[i];
            i += 1;
            if chunk.is_empty() {
                continue;
            }
            let mut fields = chunk.splitn(3, |b| *b == b'\t');
            let add = fields.next().unwrap_or_default();
            let del = fields.next().unwrap_or_default();
            let path = fields.next().unwrap_or_default();

            let (old, new) = if path.is_empty() {
                // rename: add\tdel\t\0old\0new
                let old = chunks.get(i).copied().unwrap_or_default();
                let new = chunks.get(i + 1).copied().unwrap_or_default();
                i += 2;
                (Some(old), new)
            } else {
                (None, path)
            };
            let _ = old;
            let path = String::from_utf8_lossy(new).into_owned();
            if path.is_empty() {
                continue;
            }
            let add = parse_num(add);
            let del = parse_num(del);
            result.push((path, add, del));
        }
        Ok(result)
    }

    // -----------------------------------------------------------------------
    // 写
    // -----------------------------------------------------------------------

    pub fn rev_parse_head(&self) -> Result<Oid, G4uError> {
        self.run(&["rev-parse", "HEAD"])
            .map(|s| s.trim().to_string())
    }

    /// 远端跟踪引用可达的提交集合：用于标记“已推送 / 未推送”。
    // shortcut: 每次 log 全量 rev-list --remotes；超大仓库再按时间边界或缓存优化。
    pub fn pushed_oids(&self) -> Result<HashSet<String>, G4uError> {
        let raw = self.run(&["rev-list", "--remotes"])?;
        Ok(raw
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_string)
            .collect())
    }

    /// 单个提交是否可从某个远端跟踪分支到达。
    pub fn is_pushed(&self, oid: &str) -> Result<bool, G4uError> {
        Ok(!self
            .run(&["branch", "-r", "--contains", oid])?
            .trim()
            .is_empty())
    }

    /// `ancestor` 是否为 `descendant` 的祖先（含相等）。
    pub fn is_ancestor(&self, ancestor: &str, descendant: &str) -> Result<bool, G4uError> {
        Ok(self
            .run_optional(&["merge-base", "--is-ancestor", ancestor, descendant])?
            .is_some())
    }

    /// 第一个父提交；根提交返回 None。
    pub fn first_parent(&self, oid: &str) -> Result<Option<Oid>, G4uError> {
        let raw = self.run(&["rev-list", "--parents", "-n", "1", oid])?;
        Ok(raw.split_whitespace().nth(1).map(str::to_string))
    }

    /// `from` 可达但 `exclude` 不可达的提交数。
    pub fn count_commits(&self, from: &str, exclude: &str) -> Result<u32, G4uError> {
        self.run(&["rev-list", "--count", from, &format!("^{exclude}")])
            .map(|raw| raw.trim().parse().unwrap_or(0))
    }

    /// 写入 `refs/git4u/backup/<UTC 时间>-<label>`，返回引用名。
    pub fn create_backup_ref(&self, label: &str, oid: &str) -> Result<String, G4uError> {
        let label: String = label
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
            .collect();
        let label = if label.is_empty() {
            "op".to_string()
        } else {
            label
        };
        let short: String = oid.chars().take(7).collect();
        let name = format!("refs/git4u/backup/{}-{label}-{short}", backup_stamp());
        self.run(&["update-ref", &name, oid])?;
        Ok(name)
    }

    /// 只移动 HEAD / 分支指针，保留暂存区与工作区；用于撤销提交。
    pub fn reset_soft(&self, oid: &str) -> Result<(), G4uError> {
        self.run(&["reset", "--soft", oid])?;
        Ok(())
    }
}

fn backup_stamp() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0);
    let days = seconds.div_euclid(86_400);
    let rest = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}{month:02}{day:02}-{:02}{:02}{:02}",
        rest / 3600,
        (rest % 3600) / 60,
        rest % 60
    )
}

/// Howard Hinnant 的 civil_from_days，避免为时间戳引入日期库。
fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let days = days + 719_468;
    let era = if days >= 0 { days } else { days - 146_096 } / 146_097;
    let day_of_era = days - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_pos = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_pos + 2) / 5 + 1;
    let month = if month_pos < 10 {
        month_pos + 3
    } else {
        month_pos - 9
    };
    (
        if month <= 2 { year + 1 } else { year } as i32,
        month as u32,
        day as u32,
    )
}

fn parse_backup_timestamp(name: &str) -> Option<u64> {
    let leaf = name.strip_prefix("refs/git4u/backup/")?;
    if leaf.len() < 15 || leaf.as_bytes().get(8) != Some(&b'-') {
        return None;
    }
    let year: i32 = leaf[0..4].parse().ok()?;
    let month: u32 = leaf[4..6].parse().ok()?;
    let day: u32 = leaf[6..8].parse().ok()?;
    let hour: u32 = leaf[9..11].parse().ok()?;
    let minute: u32 = leaf[11..13].parse().ok()?;
    let second: u32 = leaf[13..15].parse().ok()?;
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 59
    {
        return None;
    }
    let days = days_from_civil(year, month, day);
    if days < 0 {
        return None;
    }
    Some(days as u64 * 86_400 + hour as u64 * 3_600 + minute as u64 * 60 + second as u64)
}

/// Howard Hinnant 的 civil date → days since 1970-01-01。
fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let year = year - if month <= 2 { 1 } else { 0 };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let yoe = year - era * 400;
    let mp = if month > 2 { month - 3 } else { month + 9 } as i64;
    let doy = (153 * mp + 2) / 5 + day as i64 - 1;
    let doe = yoe as i64 * 365 + yoe as i64 / 4 - yoe as i64 / 100 + doy;
    era as i64 * 146_097 + doe - 719_468
}

fn parse_num(raw: &[u8]) -> u32 {
    if raw == b"-" {
        return 0;
    }
    String::from_utf8_lossy(raw).parse().unwrap_or(0)
}

fn parse_track(track: &str) -> (u32, u32, bool) {
    if track.contains("gone") {
        return (0, 0, true);
    }
    let pick = |key: &str| -> u32 {
        track
            .find(key)
            .and_then(|at| {
                track[at + key.len()..]
                    .split(|c: char| !c.is_ascii_digit())
                    .next()
            })
            .and_then(|n| n.parse().ok())
            .unwrap_or(0)
    };
    (pick("ahead "), pick("behind "), false)
}

fn not_a_repo(path: &Path, human: &str) -> G4uError {
    G4uError::new(ErrorKind::NotARepo, human)
        .with_cause(format!("路径：{}", path.display()))
        .with_suggestions(vec![suggest("选择其他目录", Risk::Safe, "repo.pick")])
}

fn apply_credential(cmd: &mut Command, credential: Option<&AskpassCredential>) {
    // 清空继承的 helper 链：凭证只由 Git4U 的地址级凭证 + askpass 提供。
    // 即使这次没有匹配凭证也要清空——否则 git 会回退到系统 helper（如 Git
    // Credential Manager），在无交互的 GUI 进程里弹窗或挂起数分钟，最后才以
    // 「认证失败」收场；清空后可立即返回「缺少用户名」并提示添加凭证。
    cmd.env("GIT_CONFIG_COUNT", "1");
    cmd.env("GIT_CONFIG_KEY_0", "credential.helper");
    cmd.env("GIT_CONFIG_VALUE_0", "");

    let Some(credential) = credential else {
        return;
    };
    if let Ok(exe) = std::env::current_exe() {
        cmd.env("GIT_ASKPASS", exe);
    }
    cmd.env("G4U_ASKPASS", "1");
    cmd.env("G4U_ASKPASS_USER", &credential.username);
    cmd.env("G4U_ASKPASS_PASS", &credential.password);
}

/// 预置 Basic 认证头（仅用于「验证凭证」的 ls-remote）。
/// 用 GIT_CONFIG_* 环境变量注入，避免写进命令行与操作日志。
fn apply_basic_auth(cmd: &mut Command, credential: Option<&AskpassCredential>) {
    let Some(credential) = credential else {
        return;
    };
    let token =
        base64_encode(format!("{}:{}", credential.username, credential.password).as_bytes());
    cmd.env("GIT_CONFIG_COUNT", "2");
    cmd.env("GIT_CONFIG_KEY_1", "http.extraHeader");
    cmd.env(
        "GIT_CONFIG_VALUE_1",
        format!("Authorization: Basic {token}"),
    );
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (chunk[0] as u32) << 16
            | (*chunk.get(1).unwrap_or(&0) as u32) << 8
            | *chunk.get(2).unwrap_or(&0) as u32;
        out.push(TABLE[(n >> 18) as usize & 63] as char);
        out.push(TABLE[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

fn apply_proxy(cmd: &mut Command, proxy: Option<&str>) {
    for key in [
        "http_proxy",
        "https_proxy",
        "all_proxy",
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "NO_PROXY",
        "no_proxy",
    ] {
        cmd.env_remove(key);
    }
    match proxy {
        Some(proxy) => {
            for key in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"] {
                cmd.env(key, proxy);
            }
        }
        // 明确「不使用代理」：阻止系统/环境代理影响本次命令。
        None => {
            cmd.env("NO_PROXY", "*");
        }
    }
}

fn classify_failure(stderr: &str) -> G4uError {
    let lower = stderr.to_lowercase();
    let (kind, human) = if lower.contains("index.lock") {
        (
            ErrorKind::IndexLocked,
            "仓库被另一个 Git 进程锁定（index.lock）。通常几秒后自动消失。",
        )
    } else if lower.contains("not a git repository") {
        (ErrorKind::NotARepo, "这不是一个 Git 仓库。")
    } else if lower.contains("your local changes")
        || lower.contains("would be overwritten")
        || lower.contains("please commit your changes or stash")
    {
        (
            ErrorKind::CheckoutConflict,
            "工作区有未提交改动，切换分支会覆盖它们。请先提交或搁置改动。",
        )
    } else if lower.contains("please tell me who you are")
        || lower.contains("unable to auto-detect email")
    {
        (
            ErrorKind::IdentityMissing,
            "Git 还没有配置提交者身份（user.name / user.email）。",
        )
    } else if lower.contains("authentication failed")
        || lower.contains("could not read username")
        || lower.contains("permission denied")
        || lower.contains("denied to")
        || lower.contains("bad credentials")
        || lower.contains("invalid username or password")
        || lower.contains("password authentication was removed")
        || lower.contains("returned error: 401")
        || lower.contains("returned error: 403")
    {
        (
            ErrorKind::AuthFailed,
            "远端认证失败，请检查凭证或 SSH 密钥。",
        )
    } else if lower.contains("nothing to commit") || lower.contains("no changes added to commit") {
        (ErrorKind::NothingToCommit, "没有已暂存的改动，无法提交。")
    } else if lower.contains("unmerged")
        || lower.contains("automatic merge failed")
        || lower.contains("merge conflict")
    {
        (
            ErrorKind::MidStateBlocking,
            "两边改了同样的内容（冲突），需要你来决定保留哪一边。",
        )
    } else {
        (
            ErrorKind::CommandFailed,
            "Git 命令执行失败，详见下方原始输出。",
        )
    };

    let suggestions = match kind {
        ErrorKind::IndexLocked => vec![suggest(
            "确认没有其他 Git 进程占用后重试",
            Risk::Safe,
            "repo.refresh",
        )],
        ErrorKind::CheckoutConflict => vec![suggest("取消切换并先处理改动", Risk::Safe, "manual")],
        ErrorKind::IdentityMissing => vec![suggest(
            "按下面的命令配置 user.name / user.email 后重试",
            Risk::Safe,
            "repo.refresh",
        )],
        ErrorKind::NotARepo => vec![suggest("选择其他目录", Risk::Safe, "repo.pick")],
        ErrorKind::MidStateBlocking => vec![
            suggest("打开冲突向导，逐个解决", Risk::Safe, "conflict.wizard"),
            suggest("刷新后重试", Risk::Safe, "repo.refresh"),
        ],
        _ => vec![suggest("刷新后重试", Risk::Safe, "repo.refresh")],
    };

    let mut error = G4uError::new(kind, human)
        .with_cause(stderr.to_string())
        .with_suggestions(suggestions);
    match &error.kind {
        ErrorKind::IdentityMissing => {
            error = error.with_cli(
                "git config --global user.name \"Your Name\" && git config --global user.email \"you@example.com\"",
            );
        }
        ErrorKind::IndexLocked => error = error.with_cli("rm .git/index.lock"),
        _ => {}
    }
    error
}

// ---------------------------------------------------------------------------
// GitRead
// ---------------------------------------------------------------------------

impl GitRead for SystemGit {
    fn status(&self) -> Result<RepoStatus, G4uError> {
        let head = self.head()?;
        let mid_state = self.mid_state();
        let upstream = head
            .branch
            .as_deref()
            .and_then(|branch| self.upstream(branch));

        // bare 仓库没有工作区：只读引用与 log（04-1 边界）。
        if self.is_bare {
            return Ok(RepoStatus {
                version: 0,
                head,
                upstream,
                entries: Vec::new(),
                conflicts: Vec::new(),
                mid_state,
            });
        }

        let raw = self.run_bytes(&[
            "status",
            "--porcelain=v2",
            "--untracked-files=all",
            "--ignore-submodules=none",
            "-z",
        ])?;

        let mut entries = Vec::new();
        let mut conflicts = Vec::new();
        let chunks: Vec<&[u8]> = raw.split(|b| *b == 0).collect();
        let mut i = 0;
        while i < chunks.len() {
            let chunk = chunks[i];
            i += 1;
            if chunk.is_empty() {
                continue;
            }
            match chunk[0] {
                b'1' => {
                    let text = String::from_utf8_lossy(chunk);
                    // 1 XY sub mH mI mW hH hI path（splitn 后 path 在第 9 段）
                    let mut parts = text.splitn(9, ' ');
                    let _ = parts.next();
                    let xy = parts.next().unwrap_or("..");
                    for _ in 0..6 {
                        let _ = parts.next();
                    }
                    let path = parts.next().unwrap_or_default().to_string();
                    if path.is_empty() {
                        continue;
                    }
                    let (index_state, worktree_state) = parse_xy(xy);
                    entries.push(StatusEntry {
                        path,
                        orig_path: None,
                        index_state,
                        worktree_state,
                        staged: index_state != ChangeKind::Unmodified,
                        additions: 0,
                        deletions: 0,
                    });
                }
                b'2' => {
                    let text = String::from_utf8_lossy(chunk);
                    // 2 XY sub mH mI mW hH hI Xscore path（path 在第 10 段）
                    let mut parts = text.splitn(10, ' ');
                    let _ = parts.next();
                    let xy = parts.next().unwrap_or("..");
                    for _ in 0..7 {
                        let _ = parts.next();
                    }
                    let path = parts.next().unwrap_or_default().to_string();
                    let orig = chunks
                        .get(i)
                        .map(|s| String::from_utf8_lossy(s).into_owned())
                        .unwrap_or_default();
                    i += 1;
                    let (index_state, worktree_state) = parse_xy(xy);
                    if path.is_empty() {
                        continue;
                    }
                    entries.push(StatusEntry {
                        path,
                        orig_path: if orig.is_empty() { None } else { Some(orig) },
                        index_state,
                        worktree_state,
                        staged: index_state != ChangeKind::Unmodified,
                        additions: 0,
                        deletions: 0,
                    });
                }
                b'u' => {
                    let text = String::from_utf8_lossy(chunk);
                    // u XY sub m1 m2 m3 mW h1 h2 h3 path（path 在第 11 段）
                    let mut parts = text.splitn(11, ' ');
                    let _ = parts.next();
                    let _ = parts.next();
                    for _ in 0..8 {
                        let _ = parts.next();
                    }
                    let path = parts.next().unwrap_or_default().to_string();
                    if path.is_empty() {
                        continue;
                    }
                    conflicts.push(path.clone());
                    entries.push(StatusEntry {
                        path: path.clone(),
                        orig_path: None,
                        index_state: ChangeKind::Unmerged,
                        worktree_state: ChangeKind::Unmerged,
                        staged: false,
                        additions: 0,
                        deletions: 0,
                    });
                }
                b'?' => {
                    let path = String::from_utf8_lossy(&chunk[2..]).into_owned();
                    if path.is_empty() {
                        continue;
                    }
                    entries.push(StatusEntry {
                        path,
                        orig_path: None,
                        index_state: ChangeKind::Unmodified,
                        worktree_state: ChangeKind::Untracked,
                        staged: false,
                        additions: 0,
                        deletions: 0,
                    });
                }
                _ => {}
            }
        }

        // 行级统计：worktree vs index + index vs HEAD，两者相加。
        let mut stats: std::collections::HashMap<String, (u32, u32)> =
            std::collections::HashMap::new();
        for args in [
            vec!["diff", "--numstat", "-z", "--no-color"],
            vec!["diff", "--cached", "--numstat", "-z", "--no-color"],
        ] {
            if let Ok(list) = self.numstat(&args) {
                for (path, add, del) in list {
                    let slot = stats.entry(path).or_insert((0, 0));
                    slot.0 += add;
                    slot.1 += del;
                }
            }
        }
        for entry in &mut entries {
            if let Some((add, del)) = stats.get(&entry.path) {
                entry.additions = *add;
                entry.deletions = *del;
            }
        }

        let upstream = head
            .branch
            .as_deref()
            .and_then(|branch| self.upstream(branch));

        Ok(RepoStatus {
            version: 0,
            head,
            upstream,
            entries,
            conflicts,
            mid_state,
        })
    }

    fn log(&self, limit: usize) -> Result<Vec<CommitSummary>, G4uError> {
        if self.head()?.oid.is_none() {
            return Ok(Vec::new());
        }
        let limit = limit.clamp(1, 5000).to_string();
        let raw = self.run_bytes(&[
            "log",
            "--exclude=refs/git4u/*",
            "--all",
            "--topo-order",
            "--no-color",
            "-n",
            &limit,
            "--format=%H%x00%P%x00%an%x00%ae%x00%ct%x00%s%x00%D%x1e",
        ])?;

        let mut commits = Vec::new();
        let pushed = self.pushed_oids().unwrap_or_default();
        for record in raw.split(|b| *b == 0x1e) {
            if record.is_empty() {
                continue;
            }
            let fields: Vec<&[u8]> = record.split(|b| *b == 0).collect();
            let get = |idx: usize| -> String {
                fields
                    .get(idx)
                    .map(|s| String::from_utf8_lossy(s).trim().to_string())
                    .unwrap_or_default()
            };
            let oid = get(0);
            if oid.is_empty() {
                continue;
            }
            let parents = get(1).split_whitespace().map(|s| s.to_string()).collect();
            let refs = get(6)
                .split(", ")
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
                .collect();
            commits.push(CommitSummary {
                short_oid: oid.chars().take(7).collect(),
                oid: oid.clone(),
                parents,
                author_name: get(2),
                author_email: get(3),
                committed_at: get(4).parse().unwrap_or(0),
                summary: get(5),
                refs,
                pushed: pushed.contains(&oid),
            });
        }
        Ok(commits)
    }

    fn branches(&self) -> Result<BranchListing, G4uError> {
        let raw = self.run_bytes(&[
            "for-each-ref",
            "--format=%(refname)%00%(objectname)%00%(HEAD)%00%(upstream:short)%00%(upstream:track)%00%(committerdate:unix)%1e",
            "refs/heads",
            "refs/remotes",
        ])?;

        let mut branches = Vec::new();
        for record in raw.split(|b| *b == 0x1e) {
            if record.is_empty() {
                continue;
            }
            let fields: Vec<&[u8]> = record.split(|b| *b == 0).collect();
            let get = |idx: usize| -> String {
                fields
                    .get(idx)
                    .map(|s| String::from_utf8_lossy(s).trim().to_string())
                    .unwrap_or_default()
            };
            let full_name = get(0);
            if full_name.is_empty() || full_name.ends_with("/HEAD") {
                continue;
            }
            let is_remote = full_name.starts_with("refs/remotes/");
            let short = if is_remote {
                full_name.trim_start_matches("refs/remotes/").to_string()
            } else {
                full_name.trim_start_matches("refs/heads/").to_string()
            };
            let remote = if is_remote {
                short.split('/').next().map(|s| s.to_string())
            } else {
                None
            };
            let track = get(4);
            let (ahead, behind, gone) = parse_track(&track);
            branches.push(BranchInfo {
                name: short,
                full_name,
                oid: get(1),
                is_current: get(2) == "*",
                is_remote,
                remote,
                upstream: {
                    let up = get(3);
                    if up.is_empty() {
                        None
                    } else {
                        Some(up)
                    }
                },
                track: if track.is_empty() { None } else { Some(track) },
                ahead,
                behind,
                gone,
                updated_at: get(5).parse().unwrap_or(0),
            });
        }

        let tag_raw = self.run_bytes(&[
            "for-each-ref",
            "--format=%(refname:short)%00%(objectname)%00%(objecttype)%00%(*objectname)%00%(taggername)%00%(taggeremail:trim)%00%(taggerdate:unix)%00%(subject)%00%(body)%1e",
            "refs/tags",
        ])?;
        let mut tags = Vec::new();
        for record in tag_raw.split(|b| *b == 0x1e) {
            if record.is_empty() {
                continue;
            }
            let fields: Vec<&[u8]> = record.split(|b| *b == 0).collect();
            let get = |idx: usize| -> String {
                fields
                    .get(idx)
                    .map(|s| String::from_utf8_lossy(s).trim().to_string())
                    .unwrap_or_default()
            };
            let name = get(0);
            if name.is_empty() {
                continue;
            }
            let oid = get(1);
            let is_annotated = get(2) == "tag";
            let peeled = get(3);
            let tagger_name = get(4);
            let tagger_email = get(5);
            tags.push(TagInfo {
                name,
                target_oid: if peeled.is_empty() {
                    oid.clone()
                } else {
                    peeled
                },
                oid,
                is_annotated,
                tagger_name: (!tagger_name.is_empty()).then_some(tagger_name),
                tagger_email: (!tagger_email.is_empty()).then_some(tagger_email),
                tagger_at: get(6).parse().unwrap_or(0),
                subject: get(7),
                tag_body: get(8),
            });
        }

        Ok(BranchListing { branches, tags })
    }

    fn tree_files(&self, revision: &str) -> Result<Vec<String>, G4uError> {
        if revision.is_empty() || revision.starts_with('-') {
            return Err(G4uError::new(
                ErrorKind::CommandFailed,
                "无效的分支或标签。",
            ));
        }
        let raw = self.run_bytes(&["ls-tree", "-r", "-z", "--name-only", revision])?;
        Ok(raw
            .split(|byte| *byte == 0)
            .filter(|part| !part.is_empty())
            .map(|part| String::from_utf8_lossy(part).into_owned())
            .collect())
    }

    fn diff(&self, path: &str, staged: bool) -> Result<FileDiff, G4uError> {
        let tracked = self
            .execute(&["ls-files", "--error-unmatch", "--", path], None)
            .map(|o| o.status.success())
            .unwrap_or(false);

        if !tracked && !staged {
            return untracked_diff(&self.workdir, path);
        }

        let mut args = vec!["diff", "--no-color", "--no-ext-diff", "--unified=3"];
        if staged {
            args.push("--cached");
        }
        args.push("--");
        args.push(path);
        let text = self.run(&args)?;
        Ok(parse_unified_diff(path, &text))
    }

    fn file_at(&self, revision: &str, path: &str) -> Result<Option<Vec<u8>>, G4uError> {
        let spec = if revision.is_empty() {
            format!(":{path}")
        } else {
            format!("{revision}:{path}")
        };
        let output = self.execute(&["show", &spec], None)?;
        Ok(output.status.success().then_some(output.stdout))
    }

    fn commit_detail(&self, oid: &str) -> Result<CommitDetail, G4uError> {
        let meta = self.run(&[
            "show",
            "-s",
            "--no-color",
            "--format=%H%x00%P%x00%an%x00%ae%x00%ct%x00%B",
            oid,
        ])?;
        let fields: Vec<&str> = meta.split('\0').collect();
        let get = |idx: usize| {
            fields
                .get(idx)
                .copied()
                .unwrap_or_default()
                .trim()
                .to_string()
        };
        // %s 会把首段内的换行并成空格，只有 %B 能拿到原始换行；这里自己拆首行和正文。
        let message = get(5);
        let (summary, body) = match message.split_once('\n') {
            Some((first, rest)) => (first.trim_end().to_string(), rest.trim_start().to_string()),
            None => (message, String::new()),
        };
        let full_oid = get(0);
        let commit = CommitSummary {
            short_oid: full_oid.chars().take(7).collect(),
            oid: full_oid.clone(),
            parents: get(1).split_whitespace().map(|s| s.to_string()).collect(),
            summary,
            author_name: get(2),
            author_email: get(3),
            committed_at: get(4).parse().unwrap_or(0),
            refs: Vec::new(),
            pushed: self.is_pushed(&full_oid).unwrap_or(false),
        };

        let name_status = self
            .run(&["show", "--name-status", "--no-color", "--format=", oid])
            .unwrap_or_default();
        let mut kinds: std::collections::HashMap<String, ChangeKind> =
            std::collections::HashMap::new();
        for line in name_status.lines() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let mut parts = line.split('\t');
            let code = parts.next().unwrap_or_default();
            let kind = match code.chars().next() {
                Some('A') => ChangeKind::Added,
                Some('D') => ChangeKind::Deleted,
                Some('R') => ChangeKind::Renamed,
                Some('C') => ChangeKind::Copied,
                _ => ChangeKind::Modified,
            };
            let path = if kind == ChangeKind::Renamed || kind == ChangeKind::Copied {
                parts.nth(1).unwrap_or_default()
            } else {
                parts.next().unwrap_or_default()
            };
            if !path.is_empty() {
                kinds.insert(path.to_string(), kind);
            }
        }

        let mut files = Vec::new();
        if let Ok(nums) = self.numstat(&["show", "--numstat", "-z", "--format=", oid]) {
            for (path, add, del) in nums {
                let change = kinds.remove(&path).unwrap_or(ChangeKind::Modified);
                files.push(FileStat {
                    path,
                    change,
                    additions: add,
                    deletions: del,
                });
            }
        }

        Ok(CommitDetail {
            commit,
            body,
            files,
        })
    }

    fn conflict_entries(&self) -> Result<Vec<ConflictEntry>, G4uError> {
        let stage_map = self.conflict_stage_map()?;

        // 双方摘要：ours = HEAD，theirs = MERGE_HEAD / 被摘取的提交。
        let side_meta = |rev: &str| -> SideSummary {
            let raw = self.run_opt(&["log", "-1", "--format=%an%x00%ct", rev]);
            let (author, at) = raw
                .as_deref()
                .and_then(|text| text.split_once('\0'))
                .map(|(author, at)| (author.to_string(), at.trim().parse().unwrap_or(0)))
                .unwrap_or_default();
            SideSummary {
                author,
                committed_at: at,
                additions: 0,
                deletions: 0,
            }
        };
        let ours_meta = side_meta("HEAD");
        let theirs_rev = [
            "MERGE_HEAD",
            "CHERRY_PICK_HEAD",
            "REVERT_HEAD",
            "REBASE_HEAD",
        ]
        .iter()
        .find_map(|rev| self.run_opt(&["rev-parse", rev]).map(|oid| (rev, oid)));
        let theirs_meta = theirs_rev
            .as_ref()
            .map(|(rev, _)| side_meta(rev))
            .unwrap_or_default();

        let mut entries = Vec::new();
        for (path, stages) in stage_map {
            let oid = |stage: u8| stages.get(&stage).map(|(oid, _)| oid.as_str());
            let mode = |stage: u8| stages.get(&stage).map(|(_, mode)| mode.as_str());
            let (base, ours, theirs) = (oid(1), oid(2), oid(3));

            let kind = match (base, ours, theirs) {
                (_, None, None) => ConflictKind::BothDeleted,
                (None, Some(_), Some(_)) => {
                    if self.blob_is_opaque(ours.unwrap()) || self.blob_is_opaque(theirs.unwrap()) {
                        ConflictKind::Binary
                    } else if ours == theirs && mode(2) != mode(3) {
                        ConflictKind::Mode
                    } else {
                        ConflictKind::BothAdded
                    }
                }
                (Some(_), None, Some(_)) => ConflictKind::DeletedByUs,
                (Some(_), Some(_), None) => ConflictKind::DeletedByThem,
                (Some(_), Some(ours), Some(theirs)) => {
                    if self.blob_is_opaque(ours) || self.blob_is_opaque(theirs) {
                        ConflictKind::Binary
                    } else if ours == theirs && mode(2) != mode(3) {
                        ConflictKind::Mode
                    } else {
                        ConflictKind::BothModified
                    }
                }
                // 单侧新增（重命名撞车的两个目标路径），W2 做完整重命名卡片。
                (None, Some(_), None) | (None, None, Some(_)) => ConflictKind::Rename,
            };

            let mut ours_summary = ours_meta.clone();
            let mut theirs_summary = theirs_meta.clone();
            let (add, del) = self.blob_numstat(base, ours);
            ours_summary.additions = add;
            ours_summary.deletions = del;
            let (add, del) = self.blob_numstat(base, theirs);
            theirs_summary.additions = add;
            theirs_summary.deletions = del;

            entries.push(ConflictEntry {
                path,
                kind,
                summary: ConflictSummaries {
                    ours: ours_summary,
                    theirs: theirs_summary,
                },
            });
        }

        Ok(entries)
    }

    fn conflict_sides(&self, path: &str) -> Result<ConflictSides, G4uError> {
        const LIMIT: usize = 512 * 1024;
        let stage_map = self.conflict_stage_map()?;
        let Some(stages) = stage_map.get(path) else {
            return Err(G4uError::new(
                ErrorKind::CommandFailed,
                "该文件不在冲突状态，可能已被解决。",
            ));
        };
        let read = |stage: u8| -> Option<(String, bool)> {
            let (oid, _) = stages.get(&stage)?;
            let bytes = self.run_bytes(&["cat-file", "blob", oid]).ok()?;
            if is_opaque(&bytes) {
                return None;
            }
            Some(truncate_text(&bytes, LIMIT))
        };

        let opaque = [1u8, 2, 3].iter().any(|stage| {
            stages
                .get(stage)
                .map(|(oid, _)| self.blob_is_opaque(oid))
                .unwrap_or(false)
        });
        if opaque {
            return Ok(ConflictSides {
                path: path.to_string(),
                base: None,
                ours: None,
                theirs: None,
                binary: true,
                truncated: false,
            });
        }

        let base = read(1);
        let ours = read(2);
        let theirs = read(3);
        let truncated = [(&base), (&ours), (&theirs)]
            .iter()
            .any(|item| item.as_ref().map(|(_, t)| *t).unwrap_or(false));
        Ok(ConflictSides {
            path: path.to_string(),
            base: base.map(|(text, _)| text),
            ours: ours.map(|(text, _)| text),
            theirs: theirs.map(|(text, _)| text),
            binary: false,
            truncated,
        })
    }

    fn conflict_check(&self) -> Result<ConflictCheck, G4uError> {
        let unresolved = self.conflict_paths()?;
        // 扫描面：未解决 + 已解决进暂存区的文件（合并期间解决结果都会 `git add`）。
        let mut scan: std::collections::BTreeSet<String> = unresolved.iter().cloned().collect();
        if let Ok(raw) = self.run_bytes(&["diff", "--cached", "--name-only", "-z"]) {
            for chunk in raw.split(|b| *b == 0) {
                if !chunk.is_empty() {
                    scan.insert(String::from_utf8_lossy(chunk).into_owned());
                }
            }
        }

        let mut leftover_markers = Vec::new();
        for path in &scan {
            let Ok(bytes) = fs::read(self.workdir.join(path)) else {
                continue;
            };
            if bytes.len() > 1024 * 1024 {
                continue;
            }
            let text = String::from_utf8_lossy(&bytes);
            if text.lines().any(|line| {
                line.starts_with("<<<<<<<")
                    || line.starts_with(">>>>>>>")
                    || line.starts_with("|||||||")
            }) {
                leftover_markers.push(path.clone());
            }
        }
        leftover_markers.sort();

        let eol_mixed = self
            .run(&["ls-files", "--eol"])
            .map(|raw| {
                raw.lines().any(|line| {
                    let Some((meta, path)) = line.rsplit_once('\t') else {
                        return false;
                    };
                    scan.contains(path)
                        && meta
                            .split_whitespace()
                            .any(|part| part == "w/mixed" || part == "i/mixed")
                })
            })
            .unwrap_or(false);

        Ok(ConflictCheck {
            leftover_markers,
            unresolved,
            eol_mixed,
        })
    }
}

// ---------------------------------------------------------------------------
// GitWrite
// ---------------------------------------------------------------------------

impl GitWrite for SystemGit {
    fn stage(&self, paths: &[String]) -> Result<(), G4uError> {
        let mut args = vec!["add", "-A", "--"];
        if paths.is_empty() {
            args.push(".");
        } else {
            args.extend(paths.iter().map(|s| s.as_str()));
        }
        self.run(&args)?;
        Ok(())
    }

    fn unstage(&self, paths: &[String]) -> Result<(), G4uError> {
        let unborn = self.head()?.oid.is_none();
        if unborn {
            // 无 HEAD 时 restore --staged 没有基线，改用 rm --cached 保留工作区文件。
            let mut args = vec!["rm", "-r", "--cached", "--quiet", "--"];
            if paths.is_empty() {
                args.push(".");
            } else {
                args.extend(paths.iter().map(|s| s.as_str()));
            }
            let _ = self.run(&args);
        } else {
            let mut args = vec!["restore", "--staged", "--"];
            if paths.is_empty() {
                args.push(".");
            } else {
                args.extend(paths.iter().map(|s| s.as_str()));
            }
            self.run(&args)?;
        }
        Ok(())
    }

    fn commit(&self, message: &str, amend: bool, run_hooks: bool) -> Result<Oid, G4uError> {
        if message.trim().is_empty() {
            return Err(G4uError::new(
                ErrorKind::EmptyMessage,
                "提交信息不能为空。写清楚「做了什么、为什么」。",
            ));
        }
        let mut args = vec!["commit", "-F", "-"];
        if amend {
            args.push("--amend");
        }
        if !run_hooks {
            args.push("--no-verify");
        }
        let out = self.run_with_stdin(&args, message)?;
        if out.contains("nothing to commit") {
            return Err(G4uError::new(
                ErrorKind::NothingToCommit,
                "没有已暂存的改动，无法提交。",
            ));
        }
        self.rev_parse_head()
    }

    fn checkout_branch(&self, name: &str) -> Result<(), G4uError> {
        self.run(&["switch", name])?;
        Ok(())
    }

    fn create_branch(
        &self,
        name: &str,
        start: Option<&str>,
        checkout: bool,
    ) -> Result<(), G4uError> {
        let name = name.trim();
        if self
            .execute(&["check-ref-format", "--branch", name], None)
            .map(|o| !o.status.success())
            .unwrap_or(true)
        {
            return Err(G4uError::new(
                ErrorKind::CommandFailed,
                format!("分支名「{name}」不合法。"),
            ));
        }
        if checkout {
            let mut args = vec!["switch", "-c", name];
            if let Some(start) = start {
                args.push(start);
            }
            self.run(&args)?;
        } else {
            let mut args = vec!["branch", name];
            if let Some(start) = start {
                args.push(start);
            }
            self.run(&args)?;
        }
        Ok(())
    }

    fn merge_branch(&self, branch: &str) -> Result<MergeOutcome, G4uError> {
        let name = branch.trim();
        if name.is_empty()
            || name.starts_with('-')
            || self
                .execute(&["check-ref-format", "--branch", name], None)
                .map(|o| !o.status.success())
                .unwrap_or(true)
        {
            return Err(G4uError::new(
                ErrorKind::CommandFailed,
                format!("分支名「{name}」不合法。"),
            ));
        }
        let args = ["merge", "--no-edit", name];
        let out = self.execute(&args, None)?;
        if out.status.success() {
            return Ok(MergeOutcome {
                completed: true,
                conflicts: Vec::new(),
            });
        }
        let conflicts = self.conflict_paths()?;
        if !conflicts.is_empty() {
            return Ok(MergeOutcome {
                completed: false,
                conflicts,
            });
        }
        Err(self.failure(&args, &out))
    }

    fn merge_continue(&self, message: &str) -> Result<Oid, G4uError> {
        if !self.conflict_paths()?.is_empty() {
            return Err(G4uError::new(
                ErrorKind::CommandFailed,
                "还有文件没有解决，先处理完再完成合并。",
            )
            .with_suggestions(vec![suggest(
                "回到冲突向导继续解决",
                Risk::Safe,
                "conflict.wizard",
            )]));
        }
        if message.trim().is_empty() {
            // 空信息沿用 git 生成的默认合并信息（Merge branch 'x' into 'y'）。
            self.run(&["commit", "--no-edit"])?;
        } else {
            self.run_with_stdin(&["commit", "-F", "-"], message)?;
        }
        self.rev_parse_head()
    }

    fn merge_abort(&self) -> Result<(), G4uError> {
        self.run(&["merge", "--abort"])?;
        Ok(())
    }

    fn rebase_continue(&self) -> Result<(), G4uError> {
        if !self.conflict_paths()?.is_empty() {
            return Err(G4uError::new(
                ErrorKind::CommandFailed,
                "还有文件没有解决，先处理完再继续。",
            )
            .with_suggestions(vec![suggest(
                "回到冲突向导继续解决",
                Risk::Safe,
                "conflict.wizard",
            )]));
        }
        // 提交信息沿用原信息，不弹编辑器。
        let sub = if self.git_dir.join("CHERRY_PICK_HEAD").exists() {
            "cherry-pick"
        } else if self.git_dir.join("REVERT_HEAD").exists() {
            "revert"
        } else {
            "rebase"
        };
        self.run(&["-c", "core.editor=true", sub, "--continue"])?;
        Ok(())
    }

    fn rebase_abort(&self) -> Result<(), G4uError> {
        let sub = if self.git_dir.join("rebase-merge").exists()
            || self.git_dir.join("rebase-apply").exists()
        {
            "rebase"
        } else if self.git_dir.join("CHERRY_PICK_HEAD").exists() {
            "cherry-pick"
        } else if self.git_dir.join("REVERT_HEAD").exists() {
            "revert"
        } else if self.git_dir.join("BISECT_LOG").exists() {
            self.run(&["bisect", "reset"])?;
            return Ok(());
        } else {
            return Err(G4uError::new(
                ErrorKind::CommandFailed,
                "当前没有进行中的 rebase / cherry-pick / revert 操作。",
            ));
        };
        self.run(&[sub, "--abort"])?;
        Ok(())
    }

    fn resolve_take(&self, path: &str, side: ConflictSide) -> Result<(), G4uError> {
        let flag = match side {
            ConflictSide::Ours => "--ours",
            ConflictSide::Theirs => "--theirs",
        };
        self.run(&["checkout", flag, "--", path])?;
        self.run(&["add", "--", path])?;
        Ok(())
    }

    fn resolve_with_content(&self, path: &str, content: &str) -> Result<(), G4uError> {
        if content.contains('\0') {
            return Err(G4uError::new(
                ErrorKind::CommandFailed,
                "二进制内容不能直接写入，请选择用哪一边的文件。",
            ));
        }
        // 行尾保真：按原文件（ours 优先）的主导行尾写回，避免整文件假 diff。
        let normalized = match self.conflict_stage_map()?.get(path) {
            Some(stages) => {
                if stages.values().any(|(oid, _)| self.blob_is_opaque(oid)) {
                    return Err(G4uError::new(
                        ErrorKind::CommandFailed,
                        "这个文件是二进制或特殊编码，不能文本合并，请选择用哪一边的文件。",
                    ));
                }
                let dominant = [2u8, 1, 3]
                    .iter()
                    .find_map(|stage| stages.get(stage))
                    .and_then(|(oid, _)| self.run_bytes(&["cat-file", "blob", oid]).ok())
                    .map(|bytes| dominant_eol(&bytes))
                    .unwrap_or(EolStyle::Lf);
                match dominant {
                    EolStyle::Crlf => content.replace("\r\n", "\n").replace('\n', "\r\n"),
                    EolStyle::Lf => content.replace("\r\n", "\n"),
                }
            }
            None => content.to_string(),
        };
        let full = self.workdir.join(path);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent)
                .map_err(|err| G4uError::internal(format!("创建目录失败: {err}")))?;
        }
        fs::write(&full, normalized.as_bytes())
            .map_err(|err| G4uError::internal(format!("写入合并结果失败: {err}")))?;
        self.run(&["add", "--", path])?;
        Ok(())
    }

    fn resolve_delete(&self, path: &str) -> Result<(), G4uError> {
        self.run(&["rm", "-f", "--quiet", "--", path])?;
        Ok(())
    }

    fn fetch(
        &self,
        remote: Option<&str>,
        credential: Option<&AskpassCredential>,
        proxy: Option<&str>,
    ) -> Result<String, G4uError> {
        let mut args = vec!["fetch", "--prune"];
        if let Some(remote) = remote {
            args.push(remote);
        }
        self.run_with_credential(&args, credential, proxy)
    }

    fn pull(
        &self,
        strategy: PullStrategy,
        credential: Option<&AskpassCredential>,
        proxy: Option<&str>,
    ) -> Result<(), G4uError> {
        let mode = match strategy {
            PullStrategy::Merge => "--no-rebase",
            PullStrategy::Rebase => "--rebase",
            PullStrategy::FfOnly => "--ff-only",
        };
        self.run_with_credential(&["pull", mode], credential, proxy)?;
        Ok(())
    }

    fn push(
        &self,
        remote: &str,
        branch: &str,
        set_upstream: bool,
        credential: Option<&AskpassCredential>,
        proxy: Option<&str>,
    ) -> Result<(), G4uError> {
        let mut args = vec!["push"];
        if set_upstream {
            args.push("--set-upstream");
        }
        args.push(remote);
        args.push(branch);
        self.run_with_credential(&args, credential, proxy)?;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// 解析工具
// ---------------------------------------------------------------------------

fn parse_xy(xy: &str) -> (ChangeKind, ChangeKind) {
    let mut chars = xy.chars();
    let x = map_status_char(chars.next().unwrap_or('.'));
    let y = map_status_char(chars.next().unwrap_or('.'));
    (x, y)
}

fn map_status_char(c: char) -> ChangeKind {
    match c {
        'M' => ChangeKind::Modified,
        'A' => ChangeKind::Added,
        'D' => ChangeKind::Deleted,
        'R' => ChangeKind::Renamed,
        'C' => ChangeKind::Copied,
        'U' => ChangeKind::Unmerged,
        '?' => ChangeKind::Untracked,
        _ => ChangeKind::Unmodified,
    }
}

/// 二进制或非 UTF-8（如 GBK）：不能进文本编辑器，只能选边。
fn is_opaque(bytes: &[u8]) -> bool {
    bytes.iter().take(8192).any(|b| *b == 0) || std::str::from_utf8(bytes).is_err()
}

/// 截断到字节上限并保证 UTF-8 边界；返回 (文本, 是否截断)。
fn truncate_text(bytes: &[u8], limit: usize) -> (String, bool) {
    if bytes.len() <= limit {
        return (String::from_utf8_lossy(bytes).into_owned(), false);
    }
    let mut cut = &bytes[..limit];
    while let Err(err) = std::str::from_utf8(cut) {
        cut = &cut[..err.valid_up_to()];
    }
    (String::from_utf8_lossy(cut).into_owned(), true)
}

enum EolStyle {
    Lf,
    Crlf,
}

/// 文件的主导行尾：CRLF 多于裸 LF 视为 CRLF。
fn dominant_eol(bytes: &[u8]) -> EolStyle {
    let crlf = bytes.windows(2).filter(|w| w == b"\r\n").count();
    let lf = bytes.iter().filter(|b| **b == b'\n').count();
    if crlf > lf - crlf {
        EolStyle::Crlf
    } else {
        EolStyle::Lf
    }
}

fn untracked_diff(workdir: &Path, path: &str) -> Result<FileDiff, G4uError> {
    let full = workdir.join(path);
    let bytes = match fs::read(&full) {
        Ok(bytes) => bytes,
        Err(_) => return Ok(FileDiff::empty(path)),
    };
    let mut diff = FileDiff::empty(path);
    if bytes.len() > 2 * 1024 * 1024 || bytes.iter().take(8192).any(|b| *b == 0) {
        diff.binary = true;
        return Ok(diff);
    }

    let text = String::from_utf8_lossy(&bytes);
    let mut lines: Vec<&str> = text.split('\n').collect();
    if text.ends_with('\n') {
        lines.pop();
    }
    let count = lines.len() as u32;
    let mut hunk = DiffHunk {
        header: format!("@@ -0,0 +1,{count} @@"),
        old_start: 0,
        old_lines: 0,
        new_start: 1,
        new_lines: count,
        lines: Vec::new(),
    };
    for (idx, line) in lines.iter().enumerate() {
        diff.additions += 1;
        hunk.lines.push(DiffLine {
            kind: DiffLineKind::Add,
            old_lineno: None,
            new_lineno: Some(idx as u32 + 1),
            content: line.strip_suffix('\r').unwrap_or(line).to_string(),
        });
    }
    if count > 0 {
        diff.hunks.push(hunk);
    }
    Ok(diff)
}

fn parse_unified_diff(path: &str, text: &str) -> FileDiff {
    let mut diff = FileDiff::empty(path);
    let mut current: Option<DiffHunk> = None;
    let mut old_lineno = 0u32;
    let mut new_lineno = 0u32;

    for raw in text.lines() {
        if raw.starts_with("@@") {
            if let Some(hunk) = current.take() {
                diff.hunks.push(hunk);
            }
            let (hunk, old, new) = parse_hunk_header(raw).unwrap_or_else(|| {
                (
                    DiffHunk {
                        header: raw.to_string(),
                        old_start: 0,
                        old_lines: 0,
                        new_start: 0,
                        new_lines: 0,
                        lines: Vec::new(),
                    },
                    0,
                    0,
                )
            });
            old_lineno = old;
            new_lineno = new;
            current = Some(hunk);
            continue;
        }

        if raw.starts_with("Binary files") || raw.starts_with("GIT binary patch") {
            diff.binary = true;
            continue;
        }

        let Some(hunk) = current.as_mut() else {
            if let Some(rest) = raw.strip_prefix("--- ") {
                if rest != "/dev/null" {
                    diff.old_path = Some(rest.trim_start_matches("a/").to_string());
                }
            }
            continue;
        };

        if raw.starts_with('\\') {
            continue;
        }
        let (kind, content) = if let Some(rest) = raw.strip_prefix('+') {
            (DiffLineKind::Add, rest)
        } else if let Some(rest) = raw.strip_prefix('-') {
            (DiffLineKind::Del, rest)
        } else if let Some(rest) = raw.strip_prefix(' ') {
            (DiffLineKind::Context, rest)
        } else if raw.is_empty() {
            (DiffLineKind::Context, "")
        } else {
            // 非 hunk 行（文件头 / 新 hunk 之间的元数据）结束当前 hunk。
            diff.hunks.push(current.take().unwrap());
            continue;
        };

        let (old_no, new_no) = match kind {
            DiffLineKind::Add => {
                diff.additions += 1;
                let no = Some(new_lineno);
                new_lineno += 1;
                (None, no)
            }
            DiffLineKind::Del => {
                diff.deletions += 1;
                let no = Some(old_lineno);
                old_lineno += 1;
                (no, None)
            }
            DiffLineKind::Context => {
                let old_no = Some(old_lineno);
                let new_no = Some(new_lineno);
                old_lineno += 1;
                new_lineno += 1;
                (old_no, new_no)
            }
        };
        hunk.lines.push(DiffLine {
            kind,
            old_lineno: old_no,
            new_lineno: new_no,
            content: content.strip_suffix('\r').unwrap_or(content).to_string(),
        });
    }
    if let Some(hunk) = current.take() {
        diff.hunks.push(hunk);
    }
    diff
}

fn parse_hunk_header(line: &str) -> Option<(DiffHunk, u32, u32)> {
    // @@ -12,7 +12,9 @@ context
    let mut parts = line.split_whitespace();
    let _ = parts.next(); // @@
    let old = parts.next()?.trim_start_matches('-');
    let new = parts.next()?.trim_start_matches('+');
    let (old_start, old_lines) = parse_range(old);
    let (new_start, new_lines) = parse_range(new);
    Some((
        DiffHunk {
            header: line.to_string(),
            old_start,
            old_lines,
            new_start,
            new_lines,
            lines: Vec::new(),
        },
        old_start,
        new_start,
    ))
}

fn parse_range(raw: &str) -> (u32, u32) {
    let mut parts = raw.split(',');
    let start = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let lines = parts.next().and_then(|s| s.parse().ok()).unwrap_or(1);
    (start, lines)
}

/// 统计目录占用；只跟随真实文件，跳过符号链接避免环路。
fn dir_size(path: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(path) else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| match entry.file_type() {
            Ok(kind) if kind.is_dir() => dir_size(&entry.path()),
            Ok(kind) if kind.is_file() => entry.metadata().map(|m| m.len()).unwrap_or(0),
            _ => 0,
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_log_redacts_credentials_and_quotes_arguments() {
        assert_eq!(
            redact_url("https://user:token@example.com/team/repo.git"),
            "https://***@example.com/team/repo.git"
        );
        assert_eq!(
            redact_url("https://example.com/team/repo.git"),
            "https://example.com/team/repo.git"
        );
        assert_eq!(quote_arg("src/a.txt"), "src/a.txt");
        assert_eq!(quote_arg("a b"), "\"a b\"");
        assert_eq!(quote_arg(r"D:\repo"), "\"D:\\repo\"");
    }

    #[test]
    fn parses_backup_timestamp_from_ref_name() {
        let ts = parse_backup_timestamp("refs/git4u/backup/20261108-153012-rebase-7f3a").unwrap();
        assert!(ts > 1_700_000_000);
        assert!(parse_backup_timestamp("refs/git4u/backup/no-timestamp").is_none());
        assert!(parse_backup_timestamp("refs/g4u/backup/20261108-153012-rebase").is_none());
    }

    #[test]
    fn generated_backup_stamp_is_cleanup_parseable() {
        let name = format!("refs/git4u/backup/{}-amend", backup_stamp());
        assert!(parse_backup_timestamp(&name).is_some(), "{name}");
    }

    #[test]
    fn proxy_env_sets_and_clears() {
        let mut cmd = Command::new("git");
        apply_proxy(&mut cmd, Some("socks5://127.0.0.1:1080"));
        let envs: Vec<(String, Option<String>)> = cmd
            .get_envs()
            .map(|(key, value)| {
                (
                    key.to_string_lossy().into_owned(),
                    value.map(|value| value.to_string_lossy().into_owned()),
                )
            })
            .collect();
        assert!(
            envs.iter()
                .any(|(key, value)| key.eq_ignore_ascii_case("HTTPS_PROXY")
                    && value.as_deref() == Some("socks5://127.0.0.1:1080")),
            "envs={envs:?}"
        );

        let mut direct = Command::new("git");
        apply_proxy(&mut direct, None);
        let envs: Vec<(String, Option<String>)> = direct
            .get_envs()
            .map(|(key, value)| {
                (
                    key.to_string_lossy().into_owned(),
                    value.map(|value| value.to_string_lossy().into_owned()),
                )
            })
            .collect();
        assert!(envs.iter().any(|(key, value)| {
            key.eq_ignore_ascii_case("NO_PROXY") && value.as_deref() == Some("*")
        }));
        assert!(!envs
            .iter()
            .any(|(key, value)| { key.eq_ignore_ascii_case("HTTPS_PROXY") && value.is_some() }));
    }

    #[test]
    fn classifies_github_permission_and_http_auth_errors() {
        for stderr in [
            "remote: Permission to owner/repo.git denied to user.",
            "fatal: unable to access 'https://github.com/x/y.git/': The requested URL returned error: 401",
            "fatal: unable to access 'https://github.com/x/y.git/': The requested URL returned error: 403",
            "fatal: Authentication failed for 'https://github.com/x/y.git/'",
        ] {
            let error = classify_failure(stderr);
            assert_eq!(error.kind, ErrorKind::AuthFailed, "{stderr}");
            assert!(
                error.cause_chain.iter().any(|cause| cause == stderr),
                "cause chain should keep raw stderr: {error:?}"
            );
        }
    }

    #[test]
    fn credential_env_clears_inherited_helpers_without_credential() {
        fn env_of(cmd: &Command) -> Vec<(String, Option<String>)> {
            cmd.get_envs()
                .map(|(key, value)| {
                    (
                        key.to_string_lossy().into_owned(),
                        value.map(|value| value.to_string_lossy().into_owned()),
                    )
                })
                .collect()
        }

        let mut none = Command::new("git");
        apply_credential(&mut none, None);
        let envs = env_of(&none);
        assert!(
            envs.iter()
                .any(|(key, value)| key == "GIT_CONFIG_COUNT" && value.as_deref() == Some("1")),
            "envs={envs:?}"
        );
        assert!(
            envs.iter().any(|(key, value)| key == "GIT_CONFIG_KEY_0"
                && value.as_deref() == Some("credential.helper")),
            "envs={envs:?}"
        );
        assert!(
            envs.iter()
                .any(|(key, value)| key == "GIT_CONFIG_VALUE_0" && value.as_deref() == Some("")),
            "envs={envs:?}"
        );
        assert!(!envs.iter().any(|(key, _)| key == "G4U_ASKPASS"));

        let mut some = Command::new("git");
        apply_credential(
            &mut some,
            Some(&AskpassCredential {
                username: "user".into(),
                password: "token".into(),
            }),
        );
        let envs = env_of(&some);
        assert!(envs
            .iter()
            .any(|(key, value)| key == "G4U_ASKPASS_USER" && value.as_deref() == Some("user")));
        assert!(envs.iter().any(|(key, _)| key == "GIT_ASKPASS"));

        // 验证凭证时预置 Basic 头：公共仓库也能真正校验 token。
        assert_eq!(base64_encode(b"user:token"), "dXNlcjp0b2tlbg==");
        let mut forced = Command::new("git");
        apply_credential(
            &mut forced,
            Some(&AskpassCredential {
                username: "user".into(),
                password: "token".into(),
            }),
        );
        apply_basic_auth(
            &mut forced,
            Some(&AskpassCredential {
                username: "user".into(),
                password: "token".into(),
            }),
        );
        let envs = env_of(&forced);
        assert!(envs
            .iter()
            .any(|(key, value)| key == "GIT_CONFIG_COUNT" && value.as_deref() == Some("2")));
        assert!(envs.iter().any(|(key, value)| key == "GIT_CONFIG_KEY_1"
            && value.as_deref() == Some("http.extraHeader")));
        assert!(envs.iter().any(|(key, value)| key == "GIT_CONFIG_VALUE_1"
            && value.as_deref() == Some("Authorization: Basic dXNlcjp0b2tlbg==")));
    }

    #[test]
    fn clones_a_local_repo_and_rejects_a_busy_target() {
        let base = std::env::temp_dir().join(format!(
            "g4u-core-clone-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let src = base.join("source");
        fs::create_dir_all(&src).unwrap();
        let git = |args: &[&str]| {
            let out = Command::new("git")
                .arg("-C")
                .arg(&src)
                .args(args)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {:?}: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
        };
        git(&["init", "-q"]);
        git(&["config", "user.email", "test@example.com"]);
        git(&["config", "user.name", "Test"]);
        fs::write(src.join("readme.md"), "hi\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "init"]);

        let dest = base.join("cloned");
        let url = src.to_string_lossy().into_owned();
        clone_repo(&url, &dest, None, None).unwrap();
        assert!(dest.join(".git").is_dir());
        assert_eq!(
            fs::read_to_string(dest.join("readme.md")).unwrap().trim(),
            "hi"
        );

        // 目标已存在且非空时由 git 拒绝。
        assert!(clone_repo(&url, &dest, None, None).is_err());
        fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn parses_hunk_header() {
        let (hunk, old, new) = parse_hunk_header("@@ -12,7 +12,9 @@ fn login()").unwrap();
        assert_eq!((hunk.old_start, hunk.old_lines), (12, 7));
        assert_eq!((hunk.new_start, hunk.new_lines), (12, 9));
        assert_eq!((old, new), (12, 12));
    }

    #[test]
    fn parses_track_counts() {
        assert_eq!(parse_track("[ahead 2, behind 1]"), (2, 1, false));
        assert_eq!(parse_track("[gone]"), (0, 0, true));
        assert_eq!(parse_track(""), (0, 0, false));
    }

    #[test]
    fn roundtrip_temp_repo() {
        let dir = std::env::temp_dir().join(format!(
            "g4u-core-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let git = |args: &[&str]| {
            let out = Command::new("git")
                .arg("-C")
                .arg(&dir)
                .args(args)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {:?}: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
        };
        git(&["init", "-q"]);
        git(&["config", "user.email", "test@example.com"]);
        git(&["config", "user.name", "Test"]);

        let repo = SystemGit::discover(&dir).unwrap();
        assert!(repo.status().unwrap().entries.is_empty());

        fs::write(dir.join("hello.txt"), "one\ntwo\n").unwrap();
        let status = repo.status().unwrap();
        assert_eq!(status.entries.len(), 1);
        assert_eq!(status.entries[0].path, "hello.txt");
        assert_eq!(status.entries[0].worktree_state, ChangeKind::Untracked);

        repo.stage(&[]).unwrap();
        assert_eq!(repo.status().unwrap().staged_count(), 1);

        let oid = repo.commit("init: hello\n", false, true).unwrap();
        assert_eq!(oid.len(), 40);
        assert!(repo.status().unwrap().entries.is_empty());

        fs::write(dir.join("hello.txt"), "one\ntwo\nthree\n").unwrap();
        let modified = repo.status().unwrap();
        assert_eq!(modified.entries[0].path, "hello.txt");
        assert!(modified.entries[0].additions >= 1);
        let diff = repo.diff("hello.txt", false).unwrap();
        assert_eq!(diff.additions, 1);
        assert_eq!(diff.hunks.len(), 1);

        // 未跟踪目录要展开到文件，左侧树才能显示嵌套内容。
        fs::create_dir_all(dir.join("nested/inner")).unwrap();
        fs::write(dir.join("nested/inner/file.txt"), "x\n").unwrap();
        let nested = repo.status().unwrap();
        assert!(nested.entries.iter().any(|entry| {
            entry.path == "nested/inner/file.txt" && entry.worktree_state == ChangeKind::Untracked
        }));

        let tree = repo.tree_files("HEAD").unwrap();
        assert_eq!(tree, vec!["hello.txt".to_string()]);
        assert_eq!(
            repo.file_at("HEAD", "hello.txt").unwrap().as_deref(),
            Some(&b"one\ntwo\n"[..])
        );
        assert!(repo.tree_files("--help").is_err());

        let log = repo.log(10).unwrap();
        assert_eq!(log.len(), 1);
        assert_eq!(log[0].oid, oid);

        let stats = repo.stats();
        assert_eq!(stats.commit_count, 1);
        assert_eq!(stats.branch_count, 1);
        assert!(stats.last_commit_at.unwrap_or(0) > 0);
        assert_eq!(stats.last_commit_summary.as_deref(), Some("init: hello"));
        assert!(stats.size_bytes > 0);

        let detail = repo.commit_detail(&oid).unwrap();
        assert_eq!(detail.files.len(), 1);
        assert_eq!(detail.files[0].path, "hello.txt");

        git(&["tag", "light"]);
        git(&["tag", "-a", "v1", "-m", "release v1"]);
        let listing = repo.branches().unwrap();
        let light = listing.tags.iter().find(|tag| tag.name == "light").unwrap();
        assert!(!light.is_annotated);
        assert_eq!(light.oid, oid);
        assert_eq!(light.target_oid, oid);
        assert!(light.tagger_name.is_none());
        let annotated = listing.tags.iter().find(|tag| tag.name == "v1").unwrap();
        assert!(annotated.is_annotated);
        assert_ne!(annotated.oid, oid);
        assert_eq!(annotated.target_oid, oid);
        assert_eq!(annotated.tagger_name.as_deref(), Some("Test"));
        assert_eq!(annotated.tagger_email.as_deref(), Some("test@example.com"));
        assert!(annotated.tagger_at > 0);
        assert_eq!(annotated.subject, "release v1");

        // 首段没有空行时 %s 会把换行并成空格，详情页曾因此丢失换行。
        fs::write(dir.join("hello.txt"), "one\ntwo\nthree\nfour\n").unwrap();
        repo.stage(&[]).unwrap();
        let multiline = repo
            .commit("init: hello\nbody line\n", false, true)
            .unwrap();
        let multiline_detail = repo.commit_detail(&multiline).unwrap();
        assert_eq!(multiline_detail.commit.summary, "init: hello");
        assert_eq!(multiline_detail.body, "body line");

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn parses_unified_diff_lines() {
        let diff = parse_unified_diff("src/a.rs", "@@ -1,3 +1,4 @@\n a\n-b\n+c\n+d\n e\n");
        assert_eq!(diff.additions, 2);
        assert_eq!(diff.deletions, 1);
        assert_eq!(diff.hunks.len(), 1);
        assert_eq!(diff.hunks[0].lines.len(), 5);
        assert_eq!(diff.hunks[0].lines[2].new_lineno, Some(2));
        assert_eq!(diff.hunks[0].lines[4].new_lineno, Some(4));
    }

    // -----------------------------------------------------------------------
    // 冲突处理向导（golden-repo 造冲突）
    // -----------------------------------------------------------------------

    /// 造一个含 UU / UD / DU / AA / 二进制 五种冲突的仓库；合并留给测试触发。
    fn setup_conflict_repo(dir: &Path) -> SystemGit {
        let git = |args: &[&str]| {
            let out = Command::new("git")
                .arg("-C")
                .arg(dir)
                .args(args)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {:?}: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
        };
        fs::create_dir_all(dir).unwrap();
        git(&["init", "-q", "-b", "main"]);
        git(&["config", "user.email", "test@example.com"]);
        git(&["config", "user.name", "Test"]);
        git(&["config", "core.autocrlf", "false"]);
        git(&["config", "commit.gpgsign", "false"]);

        fs::write(dir.join("uu.txt"), "base uu\n").unwrap();
        fs::write(dir.join("ud.txt"), "base ud\n").unwrap();
        fs::write(dir.join("du.txt"), "base du\n").unwrap();
        fs::write(dir.join("bin.dat"), [0u8, 1]).unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "base"]);

        git(&["switch", "-q", "-c", "theirs"]);
        fs::write(dir.join("uu.txt"), "theirs uu\n").unwrap();
        fs::write(dir.join("ud.txt"), "theirs ud\n").unwrap();
        fs::remove_file(dir.join("du.txt")).unwrap();
        fs::write(dir.join("aa.txt"), "theirs aa\n").unwrap();
        fs::write(dir.join("bin.dat"), [0u8, 3]).unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "theirs"]);

        git(&["switch", "-q", "main"]);
        fs::write(dir.join("uu.txt"), "ours uu\n").unwrap();
        fs::remove_file(dir.join("ud.txt")).unwrap();
        fs::write(dir.join("du.txt"), "ours du\n").unwrap();
        fs::write(dir.join("aa.txt"), "ours aa\n").unwrap();
        fs::write(dir.join("bin.dat"), [0u8, 2]).unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "ours"]);

        SystemGit::discover(dir).unwrap()
    }

    fn temp_dir(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "g4u-core-{tag}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    #[test]
    fn merge_branch_reports_conflicts_and_entries_carry_kinds() {
        let dir = temp_dir("conflict");
        let repo = setup_conflict_repo(&dir);
        assert_eq!(repo.mid_state(), None);

        let outcome = repo.merge_branch("theirs").unwrap();
        assert!(!outcome.completed);
        assert_eq!(outcome.conflicts.len(), 5, "{:?}", outcome.conflicts);
        assert_eq!(repo.mid_state(), Some(MidState::Merge));

        let entries = repo.conflict_entries().unwrap();
        let kind_of = |path: &str| {
            entries
                .iter()
                .find(|e| e.path == path)
                .unwrap_or_else(|| panic!("missing {path}"))
                .kind
        };
        assert_eq!(kind_of("uu.txt"), ConflictKind::BothModified);
        assert_eq!(kind_of("ud.txt"), ConflictKind::DeletedByUs);
        assert_eq!(kind_of("du.txt"), ConflictKind::DeletedByThem);
        assert_eq!(kind_of("aa.txt"), ConflictKind::BothAdded);
        assert_eq!(kind_of("bin.dat"), ConflictKind::Binary);

        let uu = entries.iter().find(|e| e.path == "uu.txt").unwrap();
        assert_eq!(uu.summary.ours.author, "Test");
        assert_eq!(uu.summary.ours.additions, 1);
        assert_eq!(uu.summary.ours.deletions, 1);
        assert_eq!(uu.summary.theirs.additions, 1);
        assert_eq!(repo.theirs_author().as_deref(), Some("Test"));

        let sides = repo.conflict_sides("uu.txt").unwrap();
        assert!(!sides.binary);
        assert_eq!(sides.base.as_deref(), Some("base uu\n"));
        assert_eq!(sides.ours.as_deref(), Some("ours uu\n"));
        assert_eq!(sides.theirs.as_deref(), Some("theirs uu\n"));

        let binary = repo.conflict_sides("bin.dat").unwrap();
        assert!(binary.binary);
        assert!(binary.ours.is_none());

        let check = repo.conflict_check().unwrap();
        assert_eq!(check.unresolved.len(), 5);
        // 未解决的文本冲突文件自带合并标记，检查器应拦下。
        assert!(check.leftover_markers.contains(&"uu.txt".to_string()));
        assert!(!check.eol_mixed);

        assert!(repo.conflict_sides("nope.txt").is_err());

        repo.merge_abort().unwrap();
        assert_eq!(repo.mid_state(), None);
        assert!(repo.conflict_entries().unwrap().is_empty());

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn resolve_modes_write_and_merge_continue_finishes() {
        let dir = temp_dir("resolve");
        let repo = setup_conflict_repo(&dir);
        assert!(!repo.merge_branch("theirs").unwrap().completed);

        repo.resolve_take("uu.txt", ConflictSide::Ours).unwrap();
        assert_eq!(fs::read_to_string(dir.join("uu.txt")).unwrap(), "ours uu\n");
        repo.resolve_take("ud.txt", ConflictSide::Theirs).unwrap();
        assert_eq!(
            fs::read_to_string(dir.join("ud.txt")).unwrap(),
            "theirs ud\n"
        );
        repo.resolve_delete("du.txt").unwrap();
        assert!(!dir.join("du.txt").exists());
        repo.resolve_take("bin.dat", ConflictSide::Theirs).unwrap();
        assert_eq!(fs::read(dir.join("bin.dat")).unwrap(), vec![0u8, 3]);

        // 专家模式路径：直接写合并结果；行尾按原文件（LF）保真。
        repo.resolve_with_content("aa.txt", "both aa\r\nsecond\r\n")
            .unwrap();
        assert_eq!(
            fs::read_to_string(dir.join("aa.txt")).unwrap(),
            "both aa\nsecond\n"
        );

        let check = repo.conflict_check().unwrap();
        assert!(check.unresolved.is_empty(), "{:?}", check.unresolved);
        assert!(
            check.leftover_markers.is_empty(),
            "{:?}",
            check.leftover_markers
        );

        // 残留标记必须被拦下。
        repo.resolve_with_content("aa.txt", "<<<<<<< HEAD\nx\n=======\ny\n>>>>>>> theirs\n")
            .unwrap();
        let check = repo.conflict_check().unwrap();
        assert!(check.leftover_markers.contains(&"aa.txt".to_string()));
        repo.resolve_with_content("aa.txt", "both aa\n").unwrap();

        let oid = repo.merge_continue("merge theirs\n").unwrap();
        assert_eq!(repo.mid_state(), None);
        assert!(repo.conflict_entries().unwrap().is_empty());
        let log = repo.log(10).unwrap();
        assert_eq!(log[0].oid, oid);
        assert_eq!(log[0].parents.len(), 2, "{:?}", log[0].parents);

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn resolve_with_content_rejects_binary_and_continue_requires_all_resolved() {
        let dir = temp_dir("guard");
        let repo = setup_conflict_repo(&dir);
        assert!(!repo.merge_branch("theirs").unwrap().completed);

        // 未解决完不允许收尾。
        assert!(repo.merge_continue("m\n").is_err());
        assert!(repo.rebase_continue().is_err());

        assert!(repo.resolve_with_content("bin.dat", "text").is_err());

        repo.merge_abort().unwrap();
        assert_eq!(repo.mid_state(), None);
        assert!(repo.merge_abort().is_err());

        fs::remove_dir_all(&dir).ok();
    }
}
