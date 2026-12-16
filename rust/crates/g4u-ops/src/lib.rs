//! g4u-ops — 应用服务层：仓库会话池、版本号、写互斥与用例编排。
//!
//! shortcut: 安全层先覆盖 commit/amend（备份引用 + JSONL Journal + soft undo）；
//! reset/删分支/stash/push 的 Precheck 与撤销在后续切片接入。
//! 这里保持 ops 是唯一的写入口，后续安全层只在此层叠加，前端无需改动。

use std::collections::{HashMap, HashSet};
use std::fs;
use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use g4u_core::{git_version, AskpassCredential, ConflictSide, GitRead, GitWrite, SystemGit};
use g4u_cred::CredentialStore;
use g4u_model::{
    suggest, suggest_target, ActivityEntry, AppInfo, AuditFinding, BackupRef, BranchListing,
    CommandTrace, CommitDetail, CommitSummary, ConflictCheck, ConflictOverview, ConflictSides,
    CredentialEntry, CredentialInput, CredentialValidation, EnvReport, EolReport, ErrorKind,
    FileDiff, FileImageDiff, FilePreview, G4uError, GitignoreFile, IgnoreMatch, LargeFile,
    LockInfo, LockReport, MergeOutcome, MidState, ObjectStats, Oid, ProxyEntry, ProxyInput,
    PushAuditReport, ReflogEntry, RemoteInfo, RepoId, RepoRefresh, RepoSettings, RepoStatus,
    RepoSummary, ResolveMode, ResolveRequest, Risk, SecretFinding, SettingsScope, SettingsView,
    UndoPlan,
};
use regex::Regex;
use serde::{Deserialize, Serialize};
use url::Url;

pub use g4u_core::{begin_command_capture, finish_command_capture};

#[derive(Debug, Default, Serialize, Deserialize)]
struct SettingsFile {
    #[serde(default)]
    global: RepoSettings,
    #[serde(default)]
    repos: HashMap<RepoId, RepoSettings>,
    #[serde(default)]
    proxies: Vec<ProxyEntry>,
}

struct Session {
    git: SystemGit,
    version: AtomicU64,
    write_lock: Mutex<()>,
}

impl Session {
    fn new(git: SystemGit) -> Self {
        Self {
            git,
            version: AtomicU64::new(1),
            write_lock: Mutex::new(()),
        }
    }

    fn bump(&self) -> u64 {
        self.version.fetch_add(1, Ordering::SeqCst) + 1
    }
}

#[derive(Serialize, Deserialize, Clone)]
struct JournalEntry {
    repo_id: String,
    at: u64,
    op: String,
    before: Option<String>,
    after: Option<String>,
    backup_ref: Option<String>,
    undoable: bool,
    /// 冲突向导的逐文件记录：涉及的文件路径。
    #[serde(default)]
    path: Option<String>,
    /// 冲突向导的逐文件记录：解决方式（ours / theirs / bothOursFirst / …）。
    #[serde(default)]
    mode: Option<String>,
}

pub struct RepoService {
    state_dir: PathBuf,
    sessions: Mutex<HashMap<RepoId, Arc<Session>>>,
    /// 已添加仓库（持久化到 repos.json，按添加顺序）。
    paths: Mutex<Vec<String>>,
    settings: Mutex<SettingsFile>,
    credentials: CredentialStore,
    /// 冲突向导会话的备份引用（repo → (head oid, backup ref)）。
    conflict_backups: Mutex<HashMap<RepoId, (String, String)>>,
}

impl RepoService {
    pub fn new(state_dir: PathBuf) -> Self {
        let paths = load_paths(&state_dir);
        let settings = load_settings(&state_dir);
        let credentials = CredentialStore::new(state_dir.clone());
        Self {
            state_dir,
            sessions: Mutex::new(HashMap::new()),
            paths: Mutex::new(paths),
            settings: Mutex::new(settings),
            credentials,
            conflict_backups: Mutex::new(HashMap::new()),
        }
    }

    fn journal_path(&self) -> PathBuf {
        self.state_dir.join("journal.jsonl")
    }

    fn append_journal(&self, entry: JournalEntry) -> Result<(), G4uError> {
        let line = serde_json::to_string(&entry)
            .map_err(|err| G4uError::internal(format!("序列化 Journal 失败: {err}")))?;
        fs::create_dir_all(&self.state_dir)
            .map_err(|err| G4uError::internal(format!("创建数据目录失败: {err}")))?;
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.journal_path())
            .map_err(|err| G4uError::internal(format!("打开 Journal 失败: {err}")))?;
        writeln!(file, "{line}")
            .map_err(|err| G4uError::internal(format!("写入 Journal 失败: {err}")))
    }

    fn journal_entries(&self) -> Vec<JournalEntry> {
        // shortcut: 每次撤销读整个 JSONL；记录量按日增长后再做尾部索引/轮转。
        fs::read_to_string(self.journal_path())
            .map(|text| {
                text.lines()
                    .filter_map(|line| serde_json::from_str(line).ok())
                    .collect()
            })
            .unwrap_or_default()
    }

    fn activity_path(&self) -> PathBuf {
        self.state_dir.join("activity.jsonl")
    }

    /// 记录一次用户操作；写日志失败不能影响操作本身。
    pub fn record_activity(
        &self,
        feature: &str,
        repo: Option<RepoId>,
        duration_ms: u64,
        commands: Vec<CommandTrace>,
        success: bool,
        error: Option<(String, String)>,
    ) {
        let (error, error_kind) = match error {
            Some((human, kind)) => (Some(human), Some(kind)),
            None => (None, None),
        };
        let repo_path = repo.as_ref().and_then(|id| {
            let paths = self.paths.lock().unwrap();
            paths
                .iter()
                .find(|path| repo_id(path) == *id)
                .map(|path| canonical(Path::new(path)))
        });
        let entry = ActivityEntry {
            at: now_ms(),
            feature: feature.to_string(),
            repo_id: repo,
            repo_path,
            success,
            duration_ms,
            commands,
            error,
            error_kind,
        };
        let Ok(line) = serde_json::to_string(&entry) else {
            return;
        };
        let _ = fs::create_dir_all(&self.state_dir);
        // shortcut: 追加写，不做轮转；日志量按操作数缓慢增长。
        let _ = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.activity_path())
            .and_then(|mut file| writeln!(file, "{line}"));
    }

    /// 返回最近的操作日志，新的在前。
    pub fn activity_log(&self, limit: usize) -> Vec<ActivityEntry> {
        let mut entries: Vec<ActivityEntry> = fs::read_to_string(self.activity_path())
            .map(|text| {
                text.lines()
                    .filter_map(|line| serde_json::from_str(line).ok())
                    .collect()
            })
            .unwrap_or_default();
        if entries.len() > limit {
            entries.drain(..entries.len() - limit);
        }
        entries.reverse();
        entries
    }

    pub fn clear_activity(&self) {
        let _ = fs::write(self.activity_path(), "");
    }

    // -----------------------------------------------------------------------
    // 仓库注册表
    // -----------------------------------------------------------------------

    /// 快速列表：只读注册路径，不跑 git。状态与统计由 `summary` 逐个补齐。
    pub fn list(&self) -> Vec<RepoSummary> {
        let paths = self.paths.lock().unwrap().clone();
        paths.iter().map(|path| self.skeleton_of(path)).collect()
    }

    /// 单个仓库的完整摘要（head/status/stats）。列表页先渲染骨架，再异步补这个。
    pub fn summary(&self, id: &str) -> Result<RepoSummary, G4uError> {
        let paths = self.paths.lock().unwrap().clone();
        let path = paths
            .into_iter()
            .find(|path| repo_id(&canonical(Path::new(path))) == id)
            .ok_or_else(|| {
                G4uError::new(
                    ErrorKind::NoSuchRepo,
                    "仓库未打开或已被移除，请从左侧重新打开。",
                )
            })?;
        Ok(self.summary_of(&path))
    }

    fn skeleton_of(&self, path: &str) -> RepoSummary {
        RepoSummary {
            id: repo_id(&canonical(Path::new(path))),
            name: Path::new(path)
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.to_string()),
            path: path.to_string(),
            valid: Path::new(path).is_dir(),
            head: None,
            staged: 0,
            unstaged: 0,
            conflicts: 0,
            ahead: 0,
            behind: 0,
            mid_state: None,
            stats: None,
            error: None,
        }
    }

    pub fn open(&self, path: &str) -> Result<RepoSummary, G4uError> {
        let git = SystemGit::discover(Path::new(path))?;
        let canonical = canonical(&git.workdir);
        let id = repo_id(&canonical);

        let summary = self.summary_for(&id, git.clone());
        self.remember(&id, &git, canonical);
        Ok(summary)
    }

    pub fn remove(&self, id: &str) -> Result<(), G4uError> {
        {
            let mut sessions = self.sessions.lock().unwrap();
            sessions.remove(id);
        }
        {
            let mut paths = self.paths.lock().unwrap();
            paths.retain(|p| repo_id(&canonical(Path::new(p))) != id);
            self.persist(&paths)?;
        }
        Ok(())
    }

    /// 从 URL 克隆到一个新目录，并直接加入已打开仓库列表。
    pub fn clone_repo(&self, url: &str, dest: &str) -> Result<RepoSummary, G4uError> {
        let url = url.trim();
        let dest = dest.trim();
        if url.is_empty() {
            return Err(G4uError::new(
                ErrorKind::CommandFailed,
                "请填写仓库地址（URL）。",
            ));
        }
        if dest.is_empty() {
            return Err(G4uError::new(ErrorKind::CommandFailed, "请选择保存位置。"));
        }
        let dest_path = Path::new(dest);
        if dest_path.exists() {
            let empty = dest_path.is_dir()
                && fs::read_dir(dest_path)
                    .map(|mut dir| dir.next().is_none())
                    .unwrap_or(false);
            if !empty {
                return Err(G4uError::new(
                    ErrorKind::CommandFailed,
                    format!("目标位置「{dest}」已存在且不是空目录，请换一个位置或文件夹名。"),
                ));
            }
        }

        let matched = self.credentials.matched(url)?;
        let credential = matched.map(|matched| {
            (
                matched.id,
                AskpassCredential {
                    username: matched.username,
                    password: matched.password,
                },
            )
        });
        let proxy = self.proxy_url(None);
        let result = g4u_core::clone_repo(
            url,
            dest_path,
            credential.as_ref().map(|(_, cred)| cred),
            proxy.as_deref(),
        );
        finish_credentialed(&self.credentials, credential, result)?;
        self.open(dest)
    }

    fn remember(&self, id: &str, git: &SystemGit, canonical_path: String) {
        {
            let mut sessions = self.sessions.lock().unwrap();
            sessions
                .entry(id.to_string())
                .or_insert_with(|| Arc::new(Session::new(git.clone())));
        }
        {
            let mut paths = self.paths.lock().unwrap();
            if !paths
                .iter()
                .any(|p| canonical(Path::new(p)) == canonical_path)
            {
                paths.push(canonical_path);
                let _ = self.persist(&paths);
            }
        }
    }

    fn persist(&self, paths: &[String]) -> Result<(), G4uError> {
        fs::create_dir_all(&self.state_dir)
            .map_err(|e| G4uError::internal(format!("创建数据目录失败: {e}")))?;
        let file = self.state_dir.join("repos.json");
        let json = serde_json::to_string_pretty(paths)
            .map_err(|e| G4uError::internal(format!("序列化仓库列表失败: {e}")))?;
        fs::write(&file, json).map_err(|e| G4uError::internal(format!("写入仓库列表失败: {e}")))
    }

    fn session(&self, id: &str) -> Result<Arc<Session>, G4uError> {
        if let Some(session) = self.sessions.lock().unwrap().get(id) {
            return Ok(session.clone());
        }
        // 会话池可被进程重启清空：按持久化路径重建。
        let paths = self.paths.lock().unwrap().clone();
        for path in paths {
            if repo_id(&canonical(Path::new(&path))) != id {
                continue;
            }
            let git = SystemGit::discover(Path::new(&path))?;
            let mut sessions = self.sessions.lock().unwrap();
            return Ok(sessions
                .entry(id.to_string())
                .or_insert_with(|| Arc::new(Session::new(git)))
                .clone());
        }
        Err(G4uError::new(
            ErrorKind::NoSuchRepo,
            "仓库未打开或已被移除，请从左侧重新打开。",
        ))
    }

    fn summary_of(&self, path: &str) -> RepoSummary {
        let canonical_path = canonical(Path::new(path));
        let id = repo_id(&canonical_path);
        match SystemGit::discover(Path::new(path)) {
            Ok(git) => {
                let mut summary = self.summary_for(&id, git);
                summary.valid = true;
                summary
            }
            Err(err) => RepoSummary {
                id,
                name: Path::new(path)
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.to_string()),
                path: path.to_string(),
                valid: false,
                head: None,
                staged: 0,
                unstaged: 0,
                conflicts: 0,
                ahead: 0,
                behind: 0,
                mid_state: None,
                stats: None,
                error: Some(err.human),
            },
        }
    }

    fn summary_for(&self, id: &str, git: SystemGit) -> RepoSummary {
        let head = git.head().ok();
        let status = git.status().ok();
        let (staged, unstaged, conflicts, mid_state, ahead, behind) = status
            .as_ref()
            .map(|s| {
                let upstream = s.upstream.as_ref();
                (
                    s.staged_count(),
                    s.unstaged_count(),
                    s.conflicts.len(),
                    s.mid_state,
                    upstream.map(|u| u.ahead).unwrap_or(0),
                    upstream.map(|u| u.behind).unwrap_or(0),
                )
            })
            .unwrap_or((0, 0, 0, None, 0, 0));
        let stats = git.stats();

        RepoSummary {
            id: id.to_string(),
            name: git.name(),
            path: git.workdir.to_string_lossy().into_owned(),
            valid: true,
            head,
            staged,
            unstaged,
            conflicts,
            ahead,
            behind,
            mid_state,
            stats: Some(stats),
            error: None,
        }
    }

    // -----------------------------------------------------------------------
    // 读用例
    // -----------------------------------------------------------------------

    pub fn status(&self, id: &str) -> Result<RepoStatus, G4uError> {
        let session = self.session(id)?;
        let mut status = session.git.status()?;
        status.version = session.bump();
        Ok(status)
    }

    pub fn log(&self, id: &str, limit: usize) -> Result<Vec<CommitSummary>, G4uError> {
        self.session(id)?.git.log(limit)
    }

    pub fn branches(&self, id: &str) -> Result<BranchListing, G4uError> {
        self.session(id)?.git.branches()
    }

    pub fn refresh(&self, id: &str) -> Result<RepoRefresh, G4uError> {
        Ok(RepoRefresh {
            status: self.status(id)?,
            log: self.log(id, 500)?,
            branches: self.branches(id)?,
        })
    }

    pub fn diff(&self, id: &str, path: &str, staged: bool) -> Result<FileDiff, G4uError> {
        self.session(id)?.git.diff(path, staged)
    }

    pub fn commit_detail(&self, id: &str, oid: &str) -> Result<CommitDetail, G4uError> {
        self.session(id)?.git.commit_detail(oid)
    }

    /// 读取仓库根目录的 `.gitignore`；不存在时返回空内容，供设置模板时追加。
    pub fn gitignore(&self, id: &str) -> Result<GitignoreFile, G4uError> {
        let session = self.session(id)?;
        let path = gitignore_path(&session)?;
        match fs::read_to_string(&path) {
            Ok(content) => Ok(GitignoreFile {
                exists: true,
                content,
            }),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(GitignoreFile {
                exists: false,
                content: String::new(),
            }),
            Err(err) => Err(G4uError::internal(format!("读取 .gitignore 失败: {err}"))),
        }
    }

    /// 设置页「关于」：应用版本由 Tauri 层传入，其余来自本机环境。
    pub fn app_info(&self, app_version: impl Into<String>) -> AppInfo {
        AppInfo {
            app_version: app_version.into(),
            git_version: git_version(),
            engine: "systemGit".into(),
            app_data_dir: self.state_dir.to_string_lossy().into_owned(),
        }
    }

    pub fn settings(&self, id: Option<&str>) -> SettingsView {
        let file = self.settings.lock().unwrap();
        let repo = id.and_then(|id| file.repos.get(id).cloned());
        let effective = repo.clone().unwrap_or_else(|| file.global.clone());
        SettingsView {
            global: file.global.clone(),
            repo,
            effective,
            proxies: file.proxies.clone(),
        }
    }

    pub fn save_settings(
        &self,
        scope: SettingsScope,
        id: Option<&str>,
        next: RepoSettings,
    ) -> Result<SettingsView, G4uError> {
        validate_protected_patterns(&next.protected_branches)?;
        let mut file = self.settings.lock().unwrap();
        if let Some(proxy_id) = &next.proxy_id {
            if !file.proxies.iter().any(|proxy| &proxy.id == proxy_id) {
                return Err(G4uError::new(
                    ErrorKind::CommandFailed,
                    "选择的代理不存在，请刷新设置后重试。",
                ));
            }
        }
        match scope {
            SettingsScope::Global => file.global = next,
            SettingsScope::Repo => {
                let id = id.ok_or_else(|| {
                    G4uError::new(
                        ErrorKind::NoSuchRepo,
                        "请先打开一个仓库，再保存仓库级设置。",
                    )
                })?;
                if !self.has_repo(id) {
                    return Err(G4uError::new(
                        ErrorKind::NoSuchRepo,
                        "仓库未打开或已被移除，无法保存仓库级设置。",
                    ));
                }
                if next == file.global {
                    file.repos.remove(id);
                } else {
                    file.repos.insert(id.to_string(), next);
                }
            }
        }
        self.persist_settings(&file)?;
        let view = {
            let repo = id.and_then(|id| file.repos.get(id).cloned());
            let effective = repo.clone().unwrap_or_else(|| file.global.clone());
            SettingsView {
                global: file.global.clone(),
                repo,
                effective,
                proxies: file.proxies.clone(),
            }
        };
        Ok(view)
    }

    // -----------------------------------------------------------------------
    // 网络代理
    // -----------------------------------------------------------------------

    pub fn reset_settings(&self) -> Result<SettingsView, G4uError> {
        let mut file = self.settings.lock().unwrap();
        file.global = RepoSettings::default();
        file.repos.clear();
        self.persist_settings(&file)?;
        Ok(SettingsView {
            global: file.global.clone(),
            repo: None,
            effective: file.global.clone(),
            proxies: file.proxies.clone(),
        })
    }

    pub fn save_proxy(&self, input: ProxyInput) -> Result<Vec<ProxyEntry>, G4uError> {
        let name = input.name.trim();
        if name.is_empty() {
            return Err(G4uError::new(
                ErrorKind::CommandFailed,
                "代理名称不能为空。",
            ));
        }
        let url = validate_proxy_url(&input.url)?;
        let id = input
            .id
            .filter(|id| !id.trim().is_empty())
            .unwrap_or_else(|| proxy_id(name, &url));
        let entry = ProxyEntry {
            id: id.clone(),
            name: name.to_string(),
            url,
        };
        let mut file = self.settings.lock().unwrap();
        if let Some(slot) = file.proxies.iter_mut().find(|proxy| proxy.id == id) {
            *slot = entry;
        } else {
            file.proxies.push(entry);
        }
        file.proxies.sort_by_key(|proxy| proxy.name.to_lowercase());
        self.persist_settings(&file)?;
        Ok(file.proxies.clone())
    }

    pub fn delete_proxy(&self, id: &str) -> Result<Vec<ProxyEntry>, G4uError> {
        let mut file = self.settings.lock().unwrap();
        file.proxies.retain(|proxy| proxy.id != id);
        if file.global.proxy_id.as_deref() == Some(id) {
            file.global.proxy_id = None;
        }
        let global = file.global.clone();
        for repo in file.repos.values_mut() {
            if repo.proxy_id.as_deref() == Some(id) {
                repo.proxy_id = None;
            }
        }
        file.repos.retain(|_, repo| *repo != global);
        self.persist_settings(&file)?;
        Ok(file.proxies.clone())
    }

    fn proxy_url(&self, id: Option<&str>) -> Option<String> {
        let view = self.settings(id);
        let proxy_id = view.effective.proxy_id?;
        view.proxies
            .into_iter()
            .find(|proxy| proxy.id == proxy_id)
            .map(|proxy| proxy.url)
    }

    fn has_repo(&self, id: &str) -> bool {
        self.paths
            .lock()
            .unwrap()
            .iter()
            .any(|path| repo_id(&canonical(Path::new(path))) == id)
    }

    fn persist_settings(&self, settings: &SettingsFile) -> Result<(), G4uError> {
        fs::create_dir_all(&self.state_dir)
            .map_err(|err| G4uError::internal(format!("创建数据目录失败: {err}")))?;
        let json = serde_json::to_string_pretty(settings)
            .map_err(|err| G4uError::internal(format!("序列化设置失败: {err}")))?;
        let file = self.state_dir.join("settings.json");
        let tmp = self.state_dir.join("settings.json.tmp");
        fs::write(&tmp, json).map_err(|err| G4uError::internal(format!("写入设置失败: {err}")))?;
        fs::rename(&tmp, &file)
            .map_err(|err| G4uError::internal(format!("替换设置文件失败: {err}")))
    }

    // -----------------------------------------------------------------------
    // 账户与凭证
    // -----------------------------------------------------------------------

    pub fn credentials(&self) -> Vec<CredentialEntry> {
        self.credentials.list()
    }

    pub fn save_credential(&self, input: CredentialInput) -> Result<CredentialEntry, G4uError> {
        self.credentials.save(input)
    }

    pub fn delete_credential(&self, id: &str) -> Result<(), G4uError> {
        self.credentials.delete(id)
    }

    pub fn validate_credential(
        &self,
        repo_id: &str,
        id: &str,
    ) -> Result<CredentialValidation, G4uError> {
        let entry = self
            .credentials
            .get(id)
            .ok_or_else(|| G4uError::new(ErrorKind::CommandFailed, "凭证不存在或已被删除。"))?;
        let session = self.session(repo_id)?;
        // 凭证里的地址只是「匹配前缀」，不一定是仓库地址（例如 https://github.com）。
        // 直接拿它做 ls-remote 会打到网页/404，被误判成凭证问题；优先用当前仓库
        // 里真正匹配这条凭证的远端地址。
        let remotes = session.git.remotes().unwrap_or_default();
        let probe_url = remotes
            .iter()
            .map(|remote| remote.url.clone())
            .find(|url| self.credentials.applies_to(id, url));
        let Some(probe_url) = probe_url else {
            return Err(G4uError::new(
                ErrorKind::CommandFailed,
                "当前仓库没有与这条凭证匹配的远端，无法验证。请打开使用该凭证的仓库后再试。",
            )
            .with_cause(format!(
                "凭证地址：{}；仓库远端：{}",
                entry.url,
                remotes
                    .iter()
                    .map(|remote| remote.url.as_str())
                    .collect::<Vec<_>>()
                    .join("、")
            ))
            .with_suggestions(vec![suggest("刷新后重试", Risk::Safe, "repo.refresh")]));
        };
        let matched = self.credentials.secret_for(id)?;
        let credential = AskpassCredential {
            username: matched.username,
            password: matched.password,
        };
        match session.git.ls_remote(
            &probe_url,
            Some(&credential),
            self.proxy_url(Some(repo_id)).as_deref(),
        ) {
            Ok(_) => {
                self.credentials.mark_used(id);
                Ok(CredentialValidation {
                    ok: true,
                    code: "ok".into(),
                    remote: Some(probe_url.clone()),
                    message: format!("验证通过（只读 ls-remote 探测 {probe_url}）。"),
                    status: "ok".into(),
                })
            }
            Err(mut error) => {
                // 只有明确的认证失败才把凭证标记为需更新；网络/代理错误不应改写状态。
                if error.kind == ErrorKind::AuthFailed {
                    self.credentials.mark_failed(id, "expired");
                    error = error.with_suggestions(vec![
                        suggest_target("更新此地址的凭证", Risk::Safe, "credentials.update", id),
                        suggest(
                            "若使用 SSH，请检查 ~/.ssh/config 与密钥",
                            Risk::Safe,
                            "manual",
                        ),
                    ]);
                }
                Err(error)
            }
        }
    }

    // -----------------------------------------------------------------------
    // 写用例（每仓库写互斥；CAS 由 git 自身对 index/ref 保证）
    // -----------------------------------------------------------------------

    pub fn stage(&self, id: &str, paths: &[String]) -> Result<(), G4uError> {
        let session = self.session(id)?;
        let _guard = session.write_lock.lock().unwrap();
        session.git.stage(paths)?;
        session.bump();
        Ok(())
    }

    /// 写入模板生成的忽略规则；追加时保留现有内容，覆盖时先写临时文件再原子替换。
    pub fn write_gitignore(&self, id: &str, content: &str, append: bool) -> Result<(), G4uError> {
        const MAX_BYTES: usize = 1024 * 1024;
        // 覆盖写入允许清空 .gitignore（删除全部规则）；追加必须有内容。
        if append && content.trim().is_empty() {
            return Err(G4uError::new(
                ErrorKind::CommandFailed,
                "追加的忽略规则不能为空。",
            ));
        }
        if content.len() > MAX_BYTES {
            return Err(G4uError::new(
                ErrorKind::CommandFailed,
                "忽略规则超过 1 MiB，请精简后再写入。",
            ));
        }

        let session = self.session(id)?;
        let path = gitignore_path(&session)?;
        let _guard = session.write_lock.lock().unwrap();

        let mut next = String::new();
        if append {
            match fs::read_to_string(&path) {
                Ok(existing) => {
                    next.push_str(&existing);
                    if !next.is_empty() && !next.ends_with('\n') {
                        next.push('\n');
                    }
                    if !next.is_empty() {
                        next.push('\n');
                    }
                }
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => {
                    return Err(G4uError::internal(format!(
                        "读取现有 .gitignore 失败，未写入: {err}"
                    )))
                }
            }
        }
        next.push_str(content);
        if !next.ends_with('\n') {
            next.push('\n');
        }

        let tmp = path.with_file_name(format!(".gitignore.g4u-{}.tmp", std::process::id()));
        fs::write(&tmp, next)
            .map_err(|err| G4uError::internal(format!("写入临时文件失败: {err}")))?;
        if let Err(err) = fs::rename(&tmp, &path) {
            let _ = fs::remove_file(&tmp);
            return Err(G4uError::internal(format!("替换 .gitignore 失败: {err}")));
        }
        session.bump();
        Ok(())
    }

    pub fn unstage(&self, id: &str, paths: &[String]) -> Result<(), G4uError> {
        let session = self.session(id)?;
        let _guard = session.write_lock.lock().unwrap();
        session.git.unstage(paths)?;
        session.bump();
        Ok(())
    }

    pub fn commit(
        &self,
        id: &str,
        message: &str,
        amend: bool,
        run_hooks: bool,
    ) -> Result<Oid, G4uError> {
        let session = self.session(id)?;
        let _guard = session.write_lock.lock().unwrap();
        let before = session.git.rev_parse_head().ok();
        let backup_ref = if amend {
            match before.as_deref() {
                Some(oid) => Some(session.git.create_backup_ref("amend", oid)?),
                None => None,
            }
        } else {
            None
        };
        let oid = session.git.commit(message, amend, run_hooks)?;
        // Journal 是尽力而为：写失败不推翻已完成的提交，备份引用仍可手工恢复。
        let undoable = before.is_some();
        let _ = self.append_journal(JournalEntry {
            repo_id: id.to_string(),
            at: now_ms(),
            op: if amend {
                "commit.amend"
            } else {
                "commit.create"
            }
            .into(),
            before,
            after: Some(oid.clone()),
            backup_ref,
            undoable,
            path: None,
            mode: None,
        });
        session.bump();
        Ok(oid)
    }

    /// 撤销最近一次可撤销的提交/Amend；只做 soft reset，暂存区与工作区保持不变。
    pub fn undo_last(&self, id: &str, expected_after: &str) -> Result<Option<Oid>, G4uError> {
        let Some(last) = self
            .journal_entries()
            .into_iter()
            .rev()
            .find(|entry| entry.repo_id == id)
        else {
            return Ok(None);
        };
        if !last.undoable || last.op == "undo" {
            return Ok(None);
        }
        let (Some(before), Some(after)) = (last.before.clone(), last.after.clone()) else {
            return Ok(None);
        };
        if after != expected_after {
            return Err(G4uError::new(
                ErrorKind::CommandFailed,
                "已有更新的提交或操作，不能撤销这条记录。",
            )
            .with_suggestions(vec![suggest("刷新后重试", Risk::Safe, "repo.refresh")]));
        }

        let session = self.session(id)?;
        let _guard = session.write_lock.lock().unwrap();
        let current = session.git.rev_parse_head()?;
        if current != after {
            return Err(
                G4uError::new(ErrorKind::CommandFailed, "HEAD 已变化，不能撤销这条记录。")
                    .with_suggestions(vec![suggest("刷新后重试", Risk::Safe, "repo.refresh")]),
            );
        }
        let backup_ref = session.git.create_backup_ref("undo", &current)?;
        session.git.reset_soft(&before)?;
        let _ = self.append_journal(JournalEntry {
            repo_id: id.to_string(),
            at: now_ms(),
            op: "undo".into(),
            before: Some(current),
            after: Some(before.clone()),
            backup_ref: Some(backup_ref),
            undoable: false,
            path: None,
            mode: None,
        });
        session.bump();
        Ok(Some(before))
    }

    /// 预览或执行「撤销到某提交」：soft reset 到目标的第一个父提交，改动保留在暂存区。
    /// 只允许撤销当前分支上、且未推送到远端的提交。
    pub fn undo_to(&self, id: &str, target: &str, dry_run: bool) -> Result<UndoPlan, G4uError> {
        let session = self.session(id)?;
        let _guard = session.write_lock.lock().unwrap();
        let current = session.git.rev_parse_head()?;
        if !session.git.is_ancestor(target, &current)? {
            return Err(
                G4uError::new(ErrorKind::CommandFailed, "只能撤销当前分支上的提交。")
                    .with_suggestions(vec![suggest("刷新后重试", Risk::Safe, "repo.refresh")]),
            );
        }
        if session.git.is_pushed(target)? {
            return Err(G4uError::new(
                ErrorKind::CommandFailed,
                "该提交已推送到远端，撤销会让本地分支与远端分叉。",
            ));
        }
        let Some(parent) = session.git.first_parent(target)? else {
            return Err(G4uError::new(
                ErrorKind::CommandFailed,
                "第一个提交没有父提交，无法撤销。",
            ));
        };
        let commits = session.git.count_commits(&current, &parent)?;
        if dry_run {
            return Ok(UndoPlan { commits });
        }
        let backup_ref = session.git.create_backup_ref("undo", &current)?;
        session.git.reset_soft(&parent)?;
        let _ = self.append_journal(JournalEntry {
            repo_id: id.to_string(),
            at: now_ms(),
            op: "undo".into(),
            before: Some(current),
            after: Some(parent),
            backup_ref: Some(backup_ref),
            undoable: false,
            path: None,
            mode: None,
        });
        session.bump();
        Ok(UndoPlan { commits })
    }

    pub fn checkout_branch(&self, id: &str, name: &str) -> Result<(), G4uError> {
        let session = self.session(id)?;
        let _guard = session.write_lock.lock().unwrap();
        session.git.checkout_branch(name)?;
        session.bump();
        Ok(())
    }

    pub fn create_branch(
        &self,
        id: &str,
        name: &str,
        start: Option<&str>,
        checkout: bool,
    ) -> Result<(), G4uError> {
        let session = self.session(id)?;
        let _guard = session.write_lock.lock().unwrap();
        session.git.create_branch(name, start, checkout)?;
        session.bump();
        Ok(())
    }

    // -----------------------------------------------------------------------
    // 同步：Fetch / Pull / Push（写互斥）
    // -----------------------------------------------------------------------

    pub fn remotes(&self, id: &str) -> Result<Vec<RemoteInfo>, G4uError> {
        self.session(id)?.git.remotes()
    }

    pub fn fetch(&self, id: &str, remote: Option<&str>) -> Result<(), G4uError> {
        let session = self.session(id)?;
        let remote = resolve_remote(&session, remote)?;
        let credential = self.credential_for(&session, &remote)?;
        let proxy = self.proxy_url(Some(id));
        let result = {
            let _guard = session.write_lock.lock().unwrap();
            session.git.fetch(
                Some(&remote),
                credential.as_ref().map(|(_, cred)| cred),
                proxy.as_deref(),
            )
        };
        let outcome = finish_sync(&session, &self.credentials, credential, result)?;
        let _ = outcome;
        let _ = self.cleanup_backups(id);
        Ok(())
    }

    pub fn pull(&self, id: &str) -> Result<(), G4uError> {
        let strategy = self.settings(Some(id)).effective.pull_strategy;
        let session = self.session(id)?;
        let branch = current_branch(&session)?;
        let remote = session
            .git
            .upstream(&branch)
            .map(|upstream| upstream.name)
            .and_then(|name| name.split('/').next().map(str::to_string))
            .unwrap_or_else(|| default_remote(&session).unwrap_or_else(|_| "origin".into()));
        let credential = self.credential_for(&session, &remote)?;
        let proxy = self.proxy_url(Some(id));
        let result = {
            let _guard = session.write_lock.lock().unwrap();
            session.git.pull(
                strategy,
                credential.as_ref().map(|(_, cred)| cred),
                proxy.as_deref(),
            )
        };
        match result {
            Ok(()) => finish_sync(&session, &self.credentials, credential, Ok(()))?,
            Err(err) => {
                // 合并冲突不算失败：认证已通过，现场交给冲突向导接管。
                let conflicted = session
                    .git
                    .status()
                    .map(|status| !status.conflicts.is_empty())
                    .unwrap_or(false);
                if !conflicted {
                    let failure: Result<(), G4uError> =
                        finish_credentialed(&self.credentials, credential, Err(err));
                    return failure;
                }
                if let Some((id, _)) = credential {
                    self.credentials.mark_used(&id);
                }
                session.bump();
            }
        }
        let _ = self.cleanup_backups(id);
        Ok(())
    }

    /// 推送前审计：保护分支、落后远端、疑似密钥、大文件。
    pub fn push_audit(&self, id: &str) -> Result<PushAuditReport, G4uError> {
        let session = self.session(id)?;
        let branch = current_branch(&session)?;
        let settings = self.settings(Some(id)).effective;
        let upstream = session.git.upstream(&branch).filter(|info| !info.gone);

        let (ahead, behind) = upstream
            .as_ref()
            .map(|info| (info.ahead, info.behind))
            .unwrap_or((0, 0));
        let mut blockers = Vec::new();
        let mut warnings = Vec::new();

        if behind > 0 {
            blockers.push(AuditFinding {
                kind: "behind".into(),
                path: None,
                detail: format!("本地落后远端 {behind} 个提交，请先 Pull。"),
            });
        }

        if settings.push_audit && branch_matches(&settings.protected_branches, &branch) {
            blockers.push(AuditFinding {
                kind: "protectedBranch".into(),
                path: None,
                detail: format!("{branch} 命中保护分支规则，推送需要二次确认。"),
            });
        }

        if settings.secret_scan {
            let diff = match &upstream {
                Some(info) => session.git.range_diff(&format!("{}..HEAD", info.name))?,
                None => session.git.head_diff().unwrap_or_default(),
            };
            blockers.extend(scan_secrets(&diff));
        }

        if settings.push_audit {
            if let Some(info) = &upstream {
                for path in session.git.range_files(&format!("{}..HEAD", info.name))? {
                    let Ok(meta) = fs::metadata(session.git.workdir.join(&path)) else {
                        continue;
                    };
                    if meta.is_file() && meta.len() > 5 * 1024 * 1024 {
                        warnings.push(AuditFinding {
                            kind: "largeFile".into(),
                            path: Some(path.clone()),
                            detail: format!("{:.1} MiB", meta.len() as f64 / 1024.0 / 1024.0),
                        });
                    }
                }
            }
        }

        Ok(PushAuditReport {
            branch,
            upstream: upstream.map(|info| info.name),
            ahead,
            behind,
            blockers,
            warnings,
        })
    }

    pub fn push(
        &self,
        id: &str,
        remote: Option<&str>,
        set_upstream: bool,
        allow_risky: bool,
    ) -> Result<(), G4uError> {
        let report = self.push_audit(id)?;
        if !report.can_push() && !allow_risky {
            return Err(G4uError::new(
                ErrorKind::CommandFailed,
                format!(
                    "推送审计未通过（{} 项），请先查看审计详情并确认。",
                    report.blockers.len()
                ),
            )
            .with_suggestions(vec![suggest(
                "查看推送审计详情",
                Risk::Caution,
                "push.audit",
            )]));
        }

        let session = self.session(id)?;
        let remote = match remote {
            Some(remote) if !remote.is_empty() => remote.to_string(),
            _ => default_remote(&session)?,
        };
        let branch = current_branch(&session)?;
        let credential = self.credential_for(&session, &remote)?;
        let proxy = self.proxy_url(Some(id));
        let result = {
            let _guard = session.write_lock.lock().unwrap();
            session.git.push(
                &remote,
                &branch,
                set_upstream,
                credential.as_ref().map(|(_, cred)| cred),
                proxy.as_deref(),
            )
        };
        finish_sync(&session, &self.credentials, credential, result)?;
        let _ = self.cleanup_backups(id);
        Ok(())
    }

    /// 工具页：工作区文件列表（已跟踪 + 未跟踪，排除忽略）。
    pub fn files(&self, id: &str) -> Result<Vec<String>, G4uError> {
        self.session(id)?.git.list_files()
    }

    /// 工具页：只读文件预览；限制大小并拒绝越界路径。
    pub fn file_preview(&self, id: &str, path: &str) -> Result<FilePreview, G4uError> {
        let session = self.session(id)?;
        let resolved = resolve_worktree_file(&session.git.workdir, path)?;
        let size = fs::metadata(&resolved)
            .map_err(|err| {
                G4uError::new(ErrorKind::CommandFailed, format!("无法读取文件信息: {err}"))
            })?
            .len();
        const LIMIT: u64 = 512 * 1024;
        let truncated = size > LIMIT;
        let bytes = if truncated {
            let mut buffer = Vec::with_capacity(LIMIT as usize);
            let file = fs::File::open(&resolved).map_err(|err| {
                G4uError::new(ErrorKind::CommandFailed, format!("无法读取文件: {err}"))
            })?;
            file.take(LIMIT).read_to_end(&mut buffer).map_err(|err| {
                G4uError::new(ErrorKind::CommandFailed, format!("无法读取文件: {err}"))
            })?;
            buffer
        } else {
            fs::read(&resolved).map_err(|err| {
                G4uError::new(ErrorKind::CommandFailed, format!("无法读取文件: {err}"))
            })?
        };
        Ok(preview_bytes(path, size, truncated, &bytes))
    }

    /// 分支/标签浏览：某个提交里的全部文件路径。
    pub fn tree_files(&self, id: &str, revision: &str) -> Result<Vec<String>, G4uError> {
        self.session(id)?.git.tree_files(revision)
    }

    /// 分支/标签浏览：读取该提交中的文件内容，而不是当前工作区版本。
    pub fn ref_file_preview(
        &self,
        id: &str,
        revision: &str,
        path: &str,
    ) -> Result<FilePreview, G4uError> {
        let session = self.session(id)?;
        let path = safe_relative_path(path)?;
        let bytes = session.git.file_at(revision, path)?.ok_or_else(|| {
            G4uError::new(ErrorKind::CommandFailed, format!("文件不存在: {path}"))
        })?;
        const LIMIT: usize = 512 * 1024;
        let size = bytes.len() as u64;
        let truncated = bytes.len() > LIMIT;
        Ok(preview_bytes(
            path,
            size,
            truncated,
            &bytes[..bytes.len().min(LIMIT)],
        ))
    }

    /// 差异预览：把工作区图片读成 data URL；非图片或过大时返回 None。
    pub fn file_image(&self, id: &str, path: &str) -> Result<Option<String>, G4uError> {
        let Some(mime) = image_mime(path) else {
            return Ok(None);
        };
        let session = self.session(id)?;
        let resolved = resolve_worktree_file(&session.git.workdir, path)?;
        const LIMIT: u64 = 10 * 1024 * 1024;
        let size = fs::metadata(&resolved)
            .map_err(|err| {
                G4uError::new(ErrorKind::CommandFailed, format!("无法读取文件信息: {err}"))
            })?
            .len();
        if size > LIMIT {
            return Ok(None);
        }
        let bytes = fs::read(&resolved).map_err(|err| {
            G4uError::new(ErrorKind::CommandFailed, format!("无法读取文件: {err}"))
        })?;
        Ok(Some(format!("data:{mime};base64,{}", base64(&bytes))))
    }

    /// SVG 前后两个版本的渲染图；其它图片格式没有可比的文本版本，返回空。
    pub fn file_image_diff(
        &self,
        id: &str,
        path: &str,
        staged: bool,
    ) -> Result<FileImageDiff, G4uError> {
        let Some(mime) = svg_mime(path) else {
            return Ok(FileImageDiff {
                before: None,
                after: None,
            });
        };
        let session = self.session(id)?;
        const LIMIT: usize = 10 * 1024 * 1024;
        let encode = |bytes: Option<Vec<u8>>| {
            bytes
                .filter(|bytes| bytes.len() <= LIMIT)
                .map(|bytes| format!("data:{mime};base64,{}", base64(&bytes)))
        };
        // 暂存区 diff 是 HEAD→index，工作区 diff 是 index→工作区。
        // shortcut: 重命名的暂存 SVG 仍按新路径查 HEAD，before 可能为空；需要时再传 oldPath。
        let before = encode(
            session
                .git
                .file_at(if staged { "HEAD" } else { "" }, path)?,
        );
        let after = if staged {
            encode(session.git.file_at("", path)?)
        } else {
            let resolved = resolve_worktree_file(&session.git.workdir, path)?;
            encode(fs::read(resolved).ok())
        };
        Ok(FileImageDiff { before, after })
    }

    /// 工具页：按大小降序返回工作区文件，最多 `limit` 条。
    pub fn large_files(&self, id: &str, limit: usize) -> Result<Vec<LargeFile>, G4uError> {
        let session = self.session(id)?;
        let mut files: Vec<LargeFile> = session
            .git
            .list_files()?
            .into_iter()
            .filter_map(|path| {
                let resolved = resolve_worktree_file(&session.git.workdir, &path).ok()?;
                let size = fs::metadata(resolved).ok()?.len();
                (size > 0).then_some(LargeFile { path, size })
            })
            .collect();
        files.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.path.cmp(&b.path)));
        files.truncate(limit.clamp(1, 500));
        Ok(files)
    }

    pub fn backup_refs(&self, id: &str) -> Result<Vec<BackupRef>, G4uError> {
        self.session(id)?.git.backup_refs()
    }

    pub fn ignore_check(&self, id: &str, path: &str) -> Result<Option<IgnoreMatch>, G4uError> {
        let relative = safe_relative_path(path)?;
        self.session(id)?.git.check_ignore(relative)
    }

    pub fn eol_report(&self, id: &str) -> Result<EolReport, G4uError> {
        self.session(id)?.git.eol_report()
    }

    pub fn object_stats(&self, id: &str) -> Result<ObjectStats, G4uError> {
        self.session(id)?.git.object_stats()
    }

    pub fn fsck(&self, id: &str) -> Result<String, G4uError> {
        self.session(id)?.git.fsck()
    }

    pub fn reflog(&self, id: &str, limit: usize) -> Result<Vec<ReflogEntry>, G4uError> {
        self.session(id)?.git.reflog(limit)
    }

    pub fn lock_report(&self, id: &str) -> Result<LockReport, G4uError> {
        let session = self.session(id)?;
        let git_dir = &session.git.git_dir;
        let index_lock = fs::metadata(git_dir.join("index.lock")).ok().map(|meta| {
            let modified_at = meta
                .modified()
                .ok()
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|duration| duration.as_secs())
                .unwrap_or(0);
            LockInfo {
                modified_at,
                age_seconds: (now_ms() / 1000).saturating_sub(modified_at),
            }
        });
        let mut state_files = Vec::new();
        for name in [
            "MERGE_HEAD",
            "CHERRY_PICK_HEAD",
            "REVERT_HEAD",
            "BISECT_LOG",
            "rebase-merge",
            "rebase-apply",
        ] {
            if git_dir.join(name).exists() {
                state_files.push(name.to_string());
            }
        }
        Ok(LockReport {
            index_lock,
            mid_state: session.git.mid_state(),
            state_files,
        })
    }

    pub fn env_report(&self, id: &str) -> Result<EnvReport, G4uError> {
        let session = self.session(id)?;
        // 报告本应用实际注入的代理，而不是进程环境变量：代理只按仓库设置
        // 注入到单次 git 命令，进程自身通常没有 *_PROXY。
        let proxy = self.proxy_url(Some(id));
        let direct = proxy.is_none();
        Ok(EnvReport {
            git_version: git_version(),
            workdir: session.git.workdir.to_string_lossy().into_owned(),
            git_dir: session.git.git_dir.to_string_lossy().into_owned(),
            hooks_path: session.git.config_get("core.hooksPath")?,
            credential_helper: session.git.config_get("credential.helper")?,
            http_proxy: proxy.clone(),
            https_proxy: proxy,
            no_proxy: direct.then(|| "*".to_string()),
        })
    }

    pub fn secret_scan(&self, id: &str, limit: usize) -> Result<Vec<SecretFinding>, G4uError> {
        let session = self.session(id)?;
        let patterns = secret_patterns();
        let limit = limit.clamp(1, 500);
        let mut findings = Vec::new();
        for path in session.git.list_files()? {
            if findings.len() >= limit {
                break;
            }
            let Ok(resolved) = resolve_worktree_file(&session.git.workdir, &path) else {
                continue;
            };
            let Ok(meta) = fs::metadata(&resolved) else {
                continue;
            };
            if !meta.is_file() || meta.len() > 256 * 1024 {
                continue;
            }
            let Ok(bytes) = fs::read(&resolved) else {
                continue;
            };
            if bytes.iter().take(8192).any(|byte| *byte == 0) {
                continue;
            }
            let text = String::from_utf8_lossy(&bytes);
            for (line_no, line) in text.lines().enumerate() {
                for (kind, regex) in &patterns {
                    if regex.is_match(line) {
                        findings.push(SecretFinding {
                            path: path.clone(),
                            line: line_no + 1,
                            pattern: (*kind).to_string(),
                        });
                        break;
                    }
                }
                if findings.len() >= limit {
                    break;
                }
            }
        }
        Ok(findings)
    }

    pub fn cleanup_backups(&self, id: &str) -> Result<usize, G4uError> {
        let days = self.settings(Some(id)).effective.backup_retention_days;
        let session = self.session(id)?;
        let _guard = session.write_lock.lock().unwrap();
        let count = session.git.cleanup_backup_refs(days)?;
        if count > 0 {
            session.bump();
        }
        Ok(count)
    }

    // -----------------------------------------------------------------------
    // 冲突处理向导（ConflictSession，全程写锁；docs/16）
    // -----------------------------------------------------------------------

    /// 进入向导：清单 + 中间态 + 对方作者 + 备份引用（首次进入即建备份）。
    pub fn conflict_overview(&self, id: &str) -> Result<ConflictOverview, G4uError> {
        let session = self.session(id)?;
        let _guard = session.write_lock.lock().unwrap();
        let entries = session.git.conflict_entries()?;
        let mid_state = session.git.mid_state();
        if entries.is_empty() && mid_state.is_none() {
            return Err(G4uError::new(
                ErrorKind::CommandFailed,
                "当前没有需要解决的冲突。",
            ));
        }
        let backup_ref = self.ensure_conflict_backup(id, &session)?;
        Ok(ConflictOverview {
            mid_state,
            entries,
            theirs_author: session.git.theirs_author(),
            backup_ref: Some(backup_ref),
        })
    }

    pub fn conflict_sides(&self, id: &str, path: &str) -> Result<ConflictSides, G4uError> {
        let session = self.session(id)?;
        let _guard = session.write_lock.lock().unwrap();
        session.git.conflict_sides(path)
    }

    pub fn conflict_check(&self, id: &str) -> Result<ConflictCheck, G4uError> {
        let session = self.session(id)?;
        let _guard = session.write_lock.lock().unwrap();
        session.git.conflict_check()
    }

    pub fn conflict_resolve(&self, request: ResolveRequest) -> Result<(), G4uError> {
        let id = request.repo_id.clone();
        let session = self.session(&id)?;
        let _guard = session.write_lock.lock().unwrap();
        let backup_ref = self.ensure_conflict_backup(&id, &session)?;
        let path = safe_relative_path(&request.path)?.to_string();

        // rebase 里 git 的 ours/theirs 与"我的/对方的"相反，按方向映射。
        let reversed = session.git.mid_state() == Some(MidState::Rebase);
        let mine = if reversed {
            ConflictSide::Theirs
        } else {
            ConflictSide::Ours
        };
        let theirs = if reversed {
            ConflictSide::Ours
        } else {
            ConflictSide::Theirs
        };

        match request.mode {
            ResolveMode::Ours => session.git.resolve_take(&path, mine)?,
            ResolveMode::Theirs => session.git.resolve_take(&path, theirs)?,
            ResolveMode::Delete => session.git.resolve_delete(&path)?,
            ResolveMode::Content => {
                let content = request
                    .content
                    .ok_or_else(|| G4uError::new(ErrorKind::CommandFailed, "缺少合并结果内容。"))?;
                session.git.resolve_with_content(&path, &content)?;
            }
            ResolveMode::BothOursFirst | ResolveMode::BothTheirsFirst => {
                let sides = session.git.conflict_sides(&path)?;
                if sides.binary || sides.truncated {
                    return Err(G4uError::new(
                        ErrorKind::CommandFailed,
                        "这个文件无法把两边拼在一起，请只保留一边。",
                    ));
                }
                let (mine_text, theirs_text) = if reversed {
                    (sides.theirs, sides.ours)
                } else {
                    (sides.ours, sides.theirs)
                };
                let (first, second) = if request.mode == ResolveMode::BothOursFirst {
                    (mine_text, theirs_text)
                } else {
                    (theirs_text, mine_text)
                };
                let merged = join_sides(first, second);
                session.git.resolve_with_content(&path, &merged)?;
            }
        }

        let _ = self.append_journal(JournalEntry {
            repo_id: id,
            at: now_ms(),
            op: "conflict.resolve".into(),
            before: None,
            after: None,
            backup_ref: Some(backup_ref),
            undoable: true,
            path: Some(path),
            mode: Some(mode_label(request.mode).into()),
        });
        session.bump();
        Ok(())
    }

    /// S5 收尾：merge / 无中间态走合并提交，rebase / cherry-pick / revert 走继续。
    pub fn conflict_finish(&self, id: &str, message: &str) -> Result<(), G4uError> {
        let session = self.session(id)?;
        let _guard = session.write_lock.lock().unwrap();
        if !session.git.conflict_entries()?.is_empty() {
            return Err(G4uError::new(
                ErrorKind::CommandFailed,
                "还有文件没有解决，先处理完再收尾。",
            )
            .with_suggestions(vec![suggest(
                "回到冲突向导继续解决",
                Risk::Safe,
                "conflict.wizard",
            )]));
        }
        let backup_ref = self.take_conflict_backup(id);
        let undoable = match session.git.mid_state() {
            Some(MidState::Merge) | None => {
                session.git.merge_continue(message)?;
                true
            }
            Some(MidState::Rebase) | Some(MidState::CherryPick) | Some(MidState::Revert) => {
                session.git.rebase_continue()?;
                false
            }
            Some(MidState::Bisect) => {
                return Err(G4uError::new(
                    ErrorKind::CommandFailed,
                    "二分查找（bisect）没有收尾提交，请在工具页结束二分。",
                ));
            }
        };
        let _ = self.append_journal(JournalEntry {
            repo_id: id.to_string(),
            at: now_ms(),
            op: "conflict.finish".into(),
            before: None,
            after: None,
            backup_ref,
            undoable,
            path: None,
            mode: None,
        });
        session.bump();
        Ok(())
    }

    /// 放弃本次操作：git 原生 abort，恢复到操作前。
    pub fn conflict_abort(&self, id: &str) -> Result<(), G4uError> {
        let session = self.session(id)?;
        let _guard = session.write_lock.lock().unwrap();
        match session.git.mid_state() {
            Some(MidState::Merge) => session.git.merge_abort()?,
            Some(MidState::Rebase)
            | Some(MidState::CherryPick)
            | Some(MidState::Revert)
            | Some(MidState::Bisect) => session.git.rebase_abort()?,
            None => {
                return Err(G4uError::new(
                    ErrorKind::CommandFailed,
                    "当前没有进行中的合并或变基操作。",
                ));
            }
        }
        let backup_ref = self.take_conflict_backup(id);
        let _ = self.append_journal(JournalEntry {
            repo_id: id.to_string(),
            at: now_ms(),
            op: "conflict.abort".into(),
            before: None,
            after: None,
            backup_ref,
            undoable: false,
            path: None,
            mode: None,
        });
        session.bump();
        Ok(())
    }

    /// 手动合并分支；冲突时返回清单而不是报错，由向导接管。
    pub fn merge_branch(&self, id: &str, name: &str) -> Result<MergeOutcome, G4uError> {
        let session = self.session(id)?;
        let _guard = session.write_lock.lock().unwrap();
        let head = session.git.rev_parse_head().ok();
        let backup_ref = head
            .as_deref()
            .map(|oid| session.git.create_backup_ref("merge", oid))
            .transpose()?;
        let outcome = session.git.merge_branch(name)?;
        let _ = self.append_journal(JournalEntry {
            repo_id: id.to_string(),
            at: now_ms(),
            op: "merge.branch".into(),
            before: head,
            after: None,
            backup_ref,
            undoable: outcome.completed,
            path: None,
            mode: Some(name.to_string()),
        });
        session.bump();
        Ok(outcome)
    }

    /// 进入向导即创建备份引用（同一 HEAD 只建一次）。
    fn ensure_conflict_backup(&self, id: &str, session: &Session) -> Result<String, G4uError> {
        let head = session.git.rev_parse_head().ok();
        {
            let map = self.conflict_backups.lock().unwrap();
            if let Some((oid, backup)) = map.get(id) {
                if Some(oid) == head.as_ref() {
                    return Ok(backup.clone());
                }
            }
        }
        let Some(head_oid) = head else {
            return Ok(String::new());
        };
        let backup = session.git.create_backup_ref("conflict", &head_oid)?;
        let _ = self.append_journal(JournalEntry {
            repo_id: id.to_string(),
            at: now_ms(),
            op: "conflict.start".into(),
            before: Some(head_oid.clone()),
            after: None,
            backup_ref: Some(backup.clone()),
            undoable: false,
            path: None,
            mode: None,
        });
        self.conflict_backups
            .lock()
            .unwrap()
            .insert(id.to_string(), (head_oid, backup.clone()));
        Ok(backup)
    }

    fn take_conflict_backup(&self, id: &str) -> Option<String> {
        self.conflict_backups
            .lock()
            .unwrap()
            .remove(id)
            .map(|(_, backup)| backup)
            .filter(|backup| !backup.is_empty())
    }

    fn credential_for(
        &self,
        session: &Session,
        remote: &str,
    ) -> Result<Option<(String, AskpassCredential)>, G4uError> {
        let Some(url) = remote_url(session, remote) else {
            return Ok(None);
        };
        let Some(matched) = self.credentials.matched(&url)? else {
            return Ok(None);
        };
        Ok(Some((
            matched.id,
            AskpassCredential {
                username: matched.username,
                password: matched.password,
            },
        )))
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

fn mode_label(mode: ResolveMode) -> &'static str {
    match mode {
        ResolveMode::Ours => "ours",
        ResolveMode::Theirs => "theirs",
        ResolveMode::BothOursFirst => "bothOursFirst",
        ResolveMode::BothTheirsFirst => "bothTheirsFirst",
        ResolveMode::Delete => "delete",
        ResolveMode::Content => "content",
    }
}

/// "两个都要"的拼接；保证两段之间恰好一个换行。
fn join_sides(first: Option<String>, second: Option<String>) -> String {
    let mut out = first.unwrap_or_default();
    if let Some(second) = second {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(&second);
    }
    out
}

fn load_paths(state_dir: &Path) -> Vec<String> {
    let file = state_dir.join("repos.json");
    let Ok(text) = fs::read_to_string(file) else {
        return Vec::new();
    };
    serde_json::from_str::<Vec<String>>(&text).unwrap_or_default()
}

fn load_settings(state_dir: &Path) -> SettingsFile {
    let file = state_dir.join("settings.json");
    let Ok(text) = fs::read_to_string(file) else {
        return SettingsFile::default();
    };
    serde_json::from_str::<SettingsFile>(&text).unwrap_or_default()
}

fn current_branch(session: &Session) -> Result<String, G4uError> {
    session.git.head()?.branch.ok_or_else(|| {
        G4uError::new(
            ErrorKind::CommandFailed,
            "当前是 detached HEAD，请先切换到一个分支再同步。",
        )
    })
}

fn default_remote(session: &Session) -> Result<String, G4uError> {
    let remotes = session.git.remotes()?;
    if remotes.iter().any(|remote| remote.name == "origin") {
        return Ok("origin".into());
    }
    remotes
        .first()
        .map(|remote| remote.name.clone())
        .ok_or_else(|| {
            G4uError::new(
                ErrorKind::CommandFailed,
                "仓库还没有配置远端，请先添加 remote。",
            )
        })
}

fn resolve_remote(session: &Session, remote: Option<&str>) -> Result<String, G4uError> {
    match remote {
        Some(remote) if !remote.is_empty() => Ok(remote.to_string()),
        _ => default_remote(session),
    }
}

fn remote_url(session: &Session, remote: &str) -> Option<String> {
    session
        .git
        .remotes()
        .ok()?
        .into_iter()
        .find(|item| item.name == remote)
        .map(|item| item.url)
}

fn finish_sync<T>(
    session: &Session,
    store: &CredentialStore,
    credential: Option<(String, AskpassCredential)>,
    result: Result<T, G4uError>,
) -> Result<T, G4uError> {
    let value = finish_credentialed(store, credential, result)?;
    session.bump();
    Ok(value)
}

/// 标记凭证使用/失效，并把认证失败转成可绑定的建议。调用方决定是否 bump 版本。
fn finish_credentialed<T>(
    store: &CredentialStore,
    credential: Option<(String, AskpassCredential)>,
    result: Result<T, G4uError>,
) -> Result<T, G4uError> {
    match result {
        Ok(value) => {
            if let Some((id, _)) = credential {
                store.mark_used(&id);
            }
            Ok(value)
        }
        Err(mut error) => {
            if error.kind == ErrorKind::AuthFailed {
                error = match credential {
                    Some((id, _)) => {
                        store.mark_failed(&id, "expired");
                        error.with_suggestions(vec![
                            suggest_target(
                                "更新此地址的凭证",
                                Risk::Safe,
                                "credentials.update",
                                id,
                            ),
                            suggest("刷新后重试", Risk::Safe, "repo.refresh"),
                            suggest(
                                "若使用 SSH，请检查 ~/.ssh/config 与密钥",
                                Risk::Safe,
                                "manual",
                            ),
                        ])
                    }
                    None => error.with_suggestions(vec![
                        suggest("添加或更新此地址的凭证", Risk::Safe, "credentials.update"),
                        suggest("刷新后重试", Risk::Safe, "repo.refresh"),
                        suggest(
                            "若使用 SSH，请检查 ~/.ssh/config 与密钥",
                            Risk::Safe,
                            "manual",
                        ),
                    ]),
                };
            }
            Err(error)
        }
    }
}

fn branch_matches(pattern: &str, branch: &str) -> bool {
    if pattern.trim().is_empty() {
        return false;
    }
    Regex::new(pattern)
        .map(|regex| regex.is_match(branch))
        .unwrap_or(false)
}

fn validate_protected_patterns(pattern: &str) -> Result<(), G4uError> {
    if pattern.trim().is_empty() {
        return Ok(());
    }
    Regex::new(pattern.trim())
        .map(|_| ())
        .map_err(|err| G4uError::new(ErrorKind::CommandFailed, format!("保护分支正则无效：{err}")))
}

fn validate_proxy_url(raw: &str) -> Result<String, G4uError> {
    let url = Url::parse(raw.trim())
        .map_err(|_| G4uError::new(ErrorKind::CommandFailed, "代理地址格式不正确。"))?;
    if !matches!(url.scheme(), "http" | "https" | "socks5" | "socks5h") {
        return Err(G4uError::new(
            ErrorKind::CommandFailed,
            "代理只支持 http、https、socks5 或 socks5h。",
        ));
    }
    if url.host_str().is_none() {
        return Err(G4uError::new(
            ErrorKind::CommandFailed,
            "代理地址缺少主机名。",
        ));
    }
    Ok(url.to_string())
}

fn proxy_id(name: &str, url: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in format!("{name}\n{url}").as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("p{hash:016x}")
}

/// shortcut: 首次 push 无 upstream 时只扫描最新提交，不做全历史扫描。
fn secret_patterns() -> Vec<(&'static str, Regex)> {
    [
        ("privateKey", r"-----BEGIN [A-Z ]*PRIVATE KEY-----"),
        ("awsKey", r"AKIA[0-9A-Z]{16}"),
        ("githubToken", r"gh[pousr]_[A-Za-z0-9]{20,}"),
        ("slackToken", r"xox[baprs]-[A-Za-z0-9-]{10,}"),
        (
            "secretAssignment",
            r#"(?i)(api[_-]?key|secret|token|password)\s*[:=]\s*['"][^'"]{8,}['"]"#,
        ),
    ]
    .iter()
    .filter_map(|(kind, pattern)| Regex::new(pattern).ok().map(|regex| (*kind, regex)))
    .collect()
}

/// shortcut: 首次 push 无 upstream 时只扫描最新提交，不做全历史扫描。
fn scan_secrets(diff: &str) -> Vec<AuditFinding> {
    let compiled = secret_patterns();

    let mut findings = Vec::new();
    let mut seen = HashSet::new();
    let mut path: Option<String> = None;
    for line in diff.lines() {
        if let Some(rest) = line.strip_prefix("+++ b/") {
            path = Some(rest.to_string());
            continue;
        }
        if line.starts_with("@@") || !line.starts_with('+') || line.starts_with("+++") {
            continue;
        }
        let content = &line[1..];
        for (kind, regex) in &compiled {
            if !regex.is_match(content) {
                continue;
            }
            let key = (path.clone().unwrap_or_default(), (*kind).to_string());
            if !seen.insert(key) {
                break;
            }
            findings.push(AuditFinding {
                kind: (*kind).into(),
                path: path.clone(),
                detail: "检测到疑似密钥，具体值已隐藏。".into(),
            });
            if findings.len() >= 20 {
                return findings;
            }
            break;
        }
    }
    findings
}

fn canonical(path: &Path) -> String {
    let resolved = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let text = resolved.to_string_lossy().into_owned();
    if cfg!(windows) {
        text.to_lowercase()
    } else {
        text
    }
}

fn repo_id(canonical_path: &str) -> RepoId {
    // FNV-1a 64：稳定、无外部依赖；仓库 id 只需在同一台机器上稳定。
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in canonical_path.as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("r{hash:016x}")
}

fn safe_relative_path(relative: &str) -> Result<&str, G4uError> {
    let invalid = relative.is_empty()
        || relative.starts_with('/')
        || relative.contains('\\')
        || relative.contains(':')
        || relative
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == ".." || part == ".git");
    if invalid {
        return Err(G4uError::new(
            ErrorKind::CommandFailed,
            "文件路径不合法或超出仓库范围。",
        ));
    }
    Ok(relative)
}

/// 统一文件预览的二进制判断与文本转换；调用方负责按上限裁剪 `bytes`。
fn preview_bytes(path: &str, size: u64, truncated: bool, bytes: &[u8]) -> FilePreview {
    let binary = bytes.iter().take(8192).any(|byte| *byte == 0);
    FilePreview {
        path: path.to_string(),
        size,
        binary,
        truncated,
        content: if binary {
            String::new()
        } else {
            String::from_utf8_lossy(bytes).into_owned()
        },
    }
}

fn svg_mime(path: &str) -> Option<&'static str> {
    let ext = Path::new(path).extension()?.to_str()?;
    ext.eq_ignore_ascii_case("svg").then_some("image/svg+xml")
}

fn image_mime(path: &str) -> Option<&'static str> {
    let ext = Path::new(path).extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "png" | "apng" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        "bmp" => Some("image/bmp"),
        "ico" => Some("image/x-icon"),
        "avif" => Some("image/avif"),
        _ => None,
    }
}

fn base64(bytes: &[u8]) -> String {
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

fn resolve_worktree_file(workdir: &Path, relative: &str) -> Result<PathBuf, G4uError> {
    let relative = safe_relative_path(relative)?;
    let base = fs::canonicalize(workdir)
        .map_err(|err| G4uError::internal(format!("无法解析仓库目录: {err}")))?;
    let resolved = fs::canonicalize(base.join(relative)).map_err(|err| {
        G4uError::new(
            ErrorKind::CommandFailed,
            format!("文件不存在或不可读: {err}"),
        )
    })?;
    if !resolved.starts_with(&base) {
        return Err(G4uError::new(
            ErrorKind::CommandFailed,
            "文件路径超出仓库范围。",
        ));
    }
    Ok(resolved)
}

fn gitignore_path(session: &Session) -> Result<PathBuf, G4uError> {
    if session.git.is_bare {
        return Err(G4uError::new(
            ErrorKind::CommandFailed,
            "裸仓库没有工作区，无法创建 .gitignore。",
        ));
    }
    Ok(session.git.workdir.join(".gitignore"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn git(dir: &Path, args: &[&str]) {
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
    }

    #[test]
    fn service_roundtrip_and_registry_persistence() {
        let root = std::env::temp_dir().join(format!(
            "g4u-ops-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let repo_dir = root.join("repo");
        let state_dir = root.join("state");
        fs::create_dir_all(&repo_dir).unwrap();

        git(&repo_dir, &["init", "-q"]);
        git(&repo_dir, &["config", "user.email", "test@example.com"]);
        git(&repo_dir, &["config", "user.name", "Test"]);

        let service = RepoService::new(state_dir.clone());
        let summary = service.open(repo_dir.to_str().unwrap()).unwrap();
        assert!(summary.valid);
        assert_eq!(service.list().len(), 1);

        fs::write(repo_dir.join("a.txt"), "a\n").unwrap();
        let status = service.status(&summary.id).unwrap();
        assert_eq!(status.entries.len(), 1);
        assert_eq!(
            status.entries[0].worktree_state,
            g4u_model::ChangeKind::Untracked
        );
        assert!(status.version >= 1);

        service.stage(&summary.id, &[]).unwrap();
        assert_eq!(service.status(&summary.id).unwrap().staged_count(), 1);

        let oid = service
            .commit(&summary.id, "init: a\n", false, true)
            .unwrap();
        let stats = service.summary(&summary.id).unwrap().stats.unwrap();
        // 列表只返回骨架，统计由 summary 补齐。
        assert!(service.list().pop().unwrap().stats.is_none());
        assert_eq!(stats.commit_count, 1);
        assert_eq!(stats.branch_count, 1);
        assert!(stats.last_commit_summary.is_some());
        assert_eq!(service.log(&summary.id, 10).unwrap().len(), 1);
        assert_eq!(
            service
                .commit_detail(&summary.id, &oid)
                .unwrap()
                .files
                .len(),
            1
        );
        let listing = service.branches(&summary.id).unwrap();
        assert!(listing.branches.iter().any(|b| b.is_current));

        let info = service.app_info("0.1.0");
        assert_eq!(info.app_version, "0.1.0");
        assert_eq!(info.engine, "systemGit");
        assert!(!info.git_version.is_empty());
        assert!(!info.app_data_dir.is_empty());

        // 新进程按持久化路径重建会话。
        let reopened = RepoService::new(state_dir);
        assert_eq!(reopened.list().len(), 1);
        assert!(reopened.status(&summary.id).is_ok());

        reopened.remove(&summary.id).unwrap();
        assert!(reopened.list().is_empty());

        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn commit_and_amend_undo_keep_changes_staged() {
        let root = std::env::temp_dir().join(format!(
            "g4u-undo-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let repo_dir = root.join("repo");
        let state_dir = root.join("state");
        fs::create_dir_all(&repo_dir).unwrap();
        git(&repo_dir, &["init", "-q"]);
        git(&repo_dir, &["config", "user.email", "test@example.com"]);
        git(&repo_dir, &["config", "user.name", "Test"]);

        let service = RepoService::new(state_dir.clone());
        let summary = service.open(repo_dir.to_str().unwrap()).unwrap();
        let id = summary.id.clone();

        fs::write(repo_dir.join("a.txt"), "one\n").unwrap();
        service.stage(&id, &[]).unwrap();
        let first = service.commit(&id, "one\n", false, true).unwrap();

        fs::write(repo_dir.join("a.txt"), "two\n").unwrap();
        service.stage(&id, &[]).unwrap();
        let second = service.commit(&id, "two\n", false, true).unwrap();

        assert_eq!(
            service.undo_last(&id, &second).unwrap(),
            Some(first.clone())
        );
        assert_eq!(service.log(&id, 10).unwrap()[0].oid, first);
        assert_eq!(service.status(&id).unwrap().staged_count(), 1);
        // 已撤销过的记录不再可撤销。
        assert_eq!(service.undo_last(&id, &second).unwrap(), None);

        fs::write(repo_dir.join("a.txt"), "three\n").unwrap();
        service.stage(&id, &[]).unwrap();
        let amended = service.commit(&id, "three\n", true, true).unwrap();
        assert_eq!(
            service.undo_last(&id, &amended).unwrap(),
            Some(first.clone())
        );
        assert_eq!(service.log(&id, 10).unwrap()[0].oid, first);
        assert_eq!(service.status(&id).unwrap().staged_count(), 1);

        let refs = Command::new("git")
            .arg("-C")
            .arg(&repo_dir)
            .args(["for-each-ref", "--format=%(refname)", "refs/git4u/backup/"])
            .output()
            .unwrap();
        let refs = String::from_utf8_lossy(&refs.stdout);
        assert!(refs.lines().count() >= 2, "{refs}");

        let journal = fs::read_to_string(state_dir.join("journal.jsonl")).unwrap();
        assert!(journal.contains("\"op\":\"commit.create\""), "{journal}");
        assert!(journal.contains("\"op\":\"commit.amend\""), "{journal}");
        assert!(journal.contains("\"op\":\"undo\""), "{journal}");
        assert!(!service.backup_refs(&id).unwrap().is_empty());

        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn undo_to_previews_counts_and_blocks_pushed_commits() {
        let root = std::env::temp_dir().join(format!(
            "g4u-undo-to-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let repo_dir = root.join("repo");
        let state_dir = root.join("state");
        fs::create_dir_all(&repo_dir).unwrap();
        git(&repo_dir, &["init", "-q"]);
        git(&repo_dir, &["config", "user.email", "test@example.com"]);
        git(&repo_dir, &["config", "user.name", "Test"]);

        let service = RepoService::new(state_dir.clone());
        let summary = service.open(repo_dir.to_str().unwrap()).unwrap();
        let id = summary.id.clone();

        fs::write(repo_dir.join("a.txt"), "one\n").unwrap();
        service.stage(&id, &[]).unwrap();
        let first = service.commit(&id, "one\n", false, true).unwrap();

        fs::write(repo_dir.join("a.txt"), "two\n").unwrap();
        service.stage(&id, &[]).unwrap();
        let second = service.commit(&id, "two\n", false, true).unwrap();

        fs::write(repo_dir.join("a.txt"), "three\n").unwrap();
        service.stage(&id, &[]).unwrap();
        let third = service.commit(&id, "three\n", false, true).unwrap();

        // 根提交没有父提交，不能 soft reset。
        assert!(service.undo_to(&id, &first, true).is_err());

        let plan = service.undo_to(&id, &second, true).unwrap();
        assert_eq!(plan.commits, 2);
        // 预览不改 HEAD。
        assert_eq!(service.log(&id, 10).unwrap()[0].oid, third);

        let plan = service.undo_to(&id, &second, false).unwrap();
        assert_eq!(plan.commits, 2);
        assert_eq!(service.log(&id, 10).unwrap()[0].oid, first);
        assert!(service.status(&id).unwrap().staged_count() > 0);
        let journal = fs::read_to_string(state_dir.join("journal.jsonl")).unwrap();
        assert!(journal.contains("\"op\":\"undo\""), "{journal}");
        assert!(!service.backup_refs(&id).unwrap().is_empty());

        // 已推送的提交不允许撤销。
        let remote_dir = root.join("remote.git");
        fs::create_dir_all(&remote_dir).unwrap();
        git(&remote_dir, &["init", "--bare", "-q"]);
        git(
            &repo_dir,
            &["remote", "add", "origin", remote_dir.to_str().unwrap()],
        );
        git(&repo_dir, &["push", "-q", "origin", "HEAD:main"]);
        assert!(service.log(&id, 10).unwrap()[0].pushed);
        assert!(service.undo_to(&id, &first, true).is_err());

        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn tool_preview_and_large_files_stay_in_worktree() {
        let root = std::env::temp_dir().join(format!(
            "g4u-tools-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let repo_dir = root.join("repo");
        let state_dir = root.join("state");
        fs::create_dir_all(repo_dir.join("src")).unwrap();
        git(&repo_dir, &["init", "-q"]);
        git(&repo_dir, &["config", "user.email", "test@example.com"]);
        git(&repo_dir, &["config", "user.name", "Test"]);
        fs::write(repo_dir.join("src/a.txt"), "hello\n").unwrap();
        fs::write(repo_dir.join("big.bin"), vec![b'x'; 4096]).unwrap();
        fs::write(repo_dir.join("binary.bin"), [0u8, 1, 2, 3]).unwrap();
        fs::write(repo_dir.join("pic.png"), [0x89, b'P', b'N', b'G']).unwrap();
        fs::write(
            repo_dir.join("logo.svg"),
            "<svg xmlns=\"http://www.w3.org/2000/svg\">one</svg>",
        )
        .unwrap();
        git(&repo_dir, &["add", "."]);
        git(&repo_dir, &["commit", "-q", "-m", "init"]);
        fs::write(
            repo_dir.join("logo.svg"),
            "<svg xmlns=\"http://www.w3.org/2000/svg\">two</svg>",
        )
        .unwrap();

        let service = RepoService::new(state_dir);
        let summary = service.open(repo_dir.to_str().unwrap()).unwrap();
        let id = summary.id;

        let files = service.files(&id).unwrap();
        assert!(files.contains(&"src/a.txt".to_string()));

        let preview = service.file_preview(&id, "src/a.txt").unwrap();
        assert_eq!(preview.content, "hello\n");
        assert!(!preview.binary);
        assert!(!preview.truncated);

        let binary = service.file_preview(&id, "binary.bin").unwrap();
        assert!(binary.binary);
        assert!(binary.content.is_empty());

        let branch = service.branches(&id).unwrap().branches[0].full_name.clone();
        let tree = service.tree_files(&id, &branch).unwrap();
        assert!(tree.contains(&"src/a.txt".to_string()), "{tree:?}");
        let head_svg = service.ref_file_preview(&id, &branch, "logo.svg").unwrap();
        assert!(head_svg.content.contains("one"));
        assert!(service
            .ref_file_preview(&id, &branch, "../outside.txt")
            .is_err());

        assert_eq!(
            service.file_image(&id, "pic.png").unwrap().as_deref(),
            Some("data:image/png;base64,iVBORw==")
        );
        assert_eq!(service.file_image(&id, "binary.bin").unwrap(), None);

        let svg = service.file_image_diff(&id, "logo.svg", false).unwrap();
        assert_ne!(svg.before, svg.after);
        assert!(svg
            .before
            .unwrap()
            .starts_with("data:image/svg+xml;base64,"));
        assert!(svg.after.unwrap().starts_with("data:image/svg+xml;base64,"));
        // 非 SVG 图片没有可比的文本版本。
        let png = service.file_image_diff(&id, "pic.png", false).unwrap();
        assert!(png.before.is_none() && png.after.is_none());

        assert!(service.file_preview(&id, "../outside.txt").is_err());
        assert!(service.file_preview(&id, "/etc/passwd").is_err());
        assert!(service.file_preview(&id, ".git/config").is_err());

        let large = service.large_files(&id, 10).unwrap();
        assert_eq!(large[0].path, "big.bin");
        assert!(large[0].size >= 4096);

        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn diagnostics_are_read_only_and_report_findings() {
        let root = std::env::temp_dir().join(format!(
            "g4u-diag-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let repo_dir = root.join("repo");
        let state_dir = root.join("state");
        fs::create_dir_all(&repo_dir).unwrap();
        git(&repo_dir, &["init", "-q"]);
        git(&repo_dir, &["config", "user.email", "test@example.com"]);
        git(&repo_dir, &["config", "user.name", "Test"]);
        git(&repo_dir, &["config", "core.autocrlf", "false"]);
        fs::write(repo_dir.join(".gitignore"), "ignored.txt\n").unwrap();
        fs::write(repo_dir.join("ignored.txt"), "ignored\n").unwrap();
        fs::write(repo_dir.join("mixed.txt"), b"a\r\nb\n").unwrap();
        fs::write(
            repo_dir.join("secret.txt"),
            "token = \"AKIA1234567890ABCDEF\"\n",
        )
        .unwrap();
        git(&repo_dir, &["add", "."]);
        git(&repo_dir, &["commit", "-q", "-m", "init"]);

        let service = RepoService::new(state_dir);
        let summary = service.open(repo_dir.to_str().unwrap()).unwrap();
        let id = summary.id;

        let ignore = service.ignore_check(&id, "ignored.txt").unwrap().unwrap();
        assert_eq!(ignore.pattern, "ignored.txt");
        assert!(service.ignore_check(&id, "mixed.txt").unwrap().is_none());
        assert!(service.ignore_check(&id, "../outside").is_err());

        let eol = service.eol_report(&id).unwrap();
        assert!(eol.mixed >= 1, "{eol:?}");

        let stats = service.object_stats(&id).unwrap();
        assert!(stats.count + stats.in_pack > 0);

        let reflog = service.reflog(&id, 10).unwrap();
        assert!(!reflog.is_empty());

        let locks = service.lock_report(&id).unwrap();
        assert!(locks.index_lock.is_none());

        let env = service.env_report(&id).unwrap();
        assert!(!env.git_version.is_empty());
        assert!(!env.workdir.is_empty());
        // 未设置代理时显式直连，不继承进程环境里的 *_PROXY。
        assert_eq!(env.http_proxy, None);
        assert_eq!(env.https_proxy, None);
        assert_eq!(env.no_proxy.as_deref(), Some("*"));

        let proxies = service
            .save_proxy(g4u_model::ProxyInput {
                id: None,
                name: "local".into(),
                url: "socks5://127.0.0.1:7890".into(),
            })
            .unwrap();
        let mut repo_settings = service.settings(Some(&id)).effective;
        repo_settings.proxy_id = Some(proxies[0].id.clone());
        service
            .save_settings(SettingsScope::Repo, Some(&id), repo_settings)
            .unwrap();
        let env = service.env_report(&id).unwrap();
        assert_eq!(env.https_proxy.as_deref(), Some("socks5://127.0.0.1:7890"));
        assert_eq!(env.http_proxy, env.https_proxy);
        assert_eq!(env.no_proxy, None);

        let secrets = service.secret_scan(&id, 100).unwrap();
        assert!(secrets.iter().any(|item| item.pattern == "awsKey"));

        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn rejects_non_repository_paths() {
        let root = std::env::temp_dir().join(format!("g4u-ops-bad-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let service = RepoService::new(root.join("state"));
        let err = service.open(root.to_str().unwrap()).unwrap_err();
        assert_eq!(err.kind, g4u_model::ErrorKind::NotARepo);
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn gitignore_templates_append_and_take_effect() {
        let root = std::env::temp_dir().join(format!(
            "g4u-ops-ignore-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let repo_dir = root.join("repo");
        fs::create_dir_all(&repo_dir).unwrap();
        git(&repo_dir, &["init", "-q"]);

        let service = RepoService::new(root.join("state"));
        let summary = service.open(repo_dir.to_str().unwrap()).unwrap();

        let initial = service.gitignore(&summary.id).unwrap();
        assert!(!initial.exists);
        assert!(initial.content.is_empty());

        service
            .write_gitignore(&summary.id, "# Rust\ntarget/\n", false)
            .unwrap();
        service
            .write_gitignore(&summary.id, "# Logs\n*.log\n", true)
            .unwrap();

        let written = service.gitignore(&summary.id).unwrap();
        assert!(written.exists);
        assert!(written.content.contains("target/"));
        assert!(written.content.contains("*.log"));

        fs::write(repo_dir.join("app.log"), "noise\n").unwrap();
        let status = service.status(&summary.id).unwrap();
        assert!(!status.entries.iter().any(|e| e.path == "app.log"));

        assert!(service.write_gitignore(&summary.id, "   ", true).is_err());
        service.write_gitignore(&summary.id, "", false).unwrap();
        assert!(service
            .gitignore(&summary.id)
            .unwrap()
            .content
            .trim()
            .is_empty());

        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn settings_scope_persist_and_validate() {
        let root = std::env::temp_dir().join(format!(
            "g4u-ops-settings-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let repo_dir = root.join("repo");
        let state_dir = root.join("state");
        fs::create_dir_all(&repo_dir).unwrap();
        git(&repo_dir, &["init", "-q"]);

        let service = RepoService::new(state_dir.clone());
        let summary = service.open(repo_dir.to_str().unwrap()).unwrap();

        let initial = service.settings(None);
        assert_eq!(initial.global.pull_strategy, g4u_model::PullStrategy::Merge);
        assert!(initial.repo.is_none());

        let mut global = initial.global.clone();
        global.protected_branches = "^(main|release/.*)$".into();
        service
            .save_settings(g4u_model::SettingsScope::Global, None, global.clone())
            .unwrap();

        let mut repo_settings = global.clone();
        repo_settings.pull_strategy = g4u_model::PullStrategy::Rebase;
        let saved = service
            .save_settings(
                g4u_model::SettingsScope::Repo,
                Some(&summary.id),
                repo_settings.clone(),
            )
            .unwrap();
        assert_eq!(saved.repo, Some(repo_settings.clone()));
        assert_eq!(
            saved.effective.pull_strategy,
            g4u_model::PullStrategy::Rebase
        );

        let reopened = RepoService::new(state_dir);
        let persisted = reopened.settings(Some(&summary.id));
        assert_eq!(persisted.repo, Some(repo_settings.clone()));

        let cleared = reopened
            .save_settings(g4u_model::SettingsScope::Repo, Some(&summary.id), global)
            .unwrap();
        assert!(cleared.repo.is_none());

        let mut invalid = cleared.global.clone();
        invalid.protected_branches = "([".into();
        assert!(reopened
            .save_settings(g4u_model::SettingsScope::Global, None, invalid)
            .is_err());

        let reset = reopened.reset_settings().unwrap();
        assert_eq!(reset.global.pull_strategy, g4u_model::PullStrategy::Merge);
        assert!(reset.repo.is_none());

        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn cleanup_old_backup_refs_by_name_timestamp() {
        let root = std::env::temp_dir().join(format!(
            "g4u-ops-backup-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let repo_dir = root.join("repo");
        fs::create_dir_all(&repo_dir).unwrap();
        git(&repo_dir, &["init", "-q"]);
        git(&repo_dir, &["config", "user.email", "test@example.com"]);
        git(&repo_dir, &["config", "user.name", "Test"]);
        fs::write(repo_dir.join("a.txt"), "a\n").unwrap();
        git(&repo_dir, &["add", "."]);
        git(&repo_dir, &["commit", "-q", "-m", "init"]);
        git(
            &repo_dir,
            &[
                "update-ref",
                "refs/git4u/backup/20200101-000000-test",
                "HEAD",
            ],
        );

        let service = RepoService::new(root.join("state"));
        let summary = service.open(repo_dir.to_str().unwrap()).unwrap();
        assert_eq!(service.cleanup_backups(&summary.id).unwrap(), 1);
        let refs = Command::new("git")
            .arg("-C")
            .arg(&repo_dir)
            .args(["show-ref"])
            .output()
            .unwrap();
        assert!(!String::from_utf8_lossy(&refs.stdout).contains("refs/git4u/backup/"));

        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn proxy_crud_and_settings_references() {
        let root = std::env::temp_dir().join(format!(
            "g4u-ops-proxy-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let repo_dir = root.join("repo");
        let state_dir = root.join("state");
        fs::create_dir_all(&repo_dir).unwrap();
        git(&repo_dir, &["init", "-q"]);

        let service = RepoService::new(state_dir.clone());
        let summary = service.open(repo_dir.to_str().unwrap()).unwrap();

        let proxies = service
            .save_proxy(g4u_model::ProxyInput {
                id: None,
                name: "公司代理".into(),
                url: "http://proxy.company.com:8080".into(),
            })
            .unwrap();
        assert_eq!(proxies.len(), 1);
        let proxy_id = proxies[0].id.clone();

        let mut global = service.settings(None).global;
        global.proxy_id = Some(proxy_id.clone());
        let saved = service
            .save_settings(g4u_model::SettingsScope::Global, None, global.clone())
            .unwrap();
        assert_eq!(saved.effective.proxy_id.as_deref(), Some(proxy_id.as_str()));

        let mut repo_settings = global.clone();
        repo_settings.proxy_id = None;
        let saved = service
            .save_settings(
                g4u_model::SettingsScope::Repo,
                Some(&summary.id),
                repo_settings,
            )
            .unwrap();
        assert!(saved.effective.proxy_id.is_none());

        service.delete_proxy(&proxy_id).unwrap();
        let after = service.settings(Some(&summary.id));
        assert!(after.proxies.is_empty());
        assert!(after.global.proxy_id.is_none());
        assert!(after.effective.proxy_id.is_none());

        assert!(service
            .save_proxy(g4u_model::ProxyInput {
                id: None,
                name: "bad".into(),
                url: "ftp://proxy".into(),
            })
            .is_err());

        let reopened = RepoService::new(state_dir);
        assert!(reopened.settings(Some(&summary.id)).proxies.is_empty());

        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn sync_push_fetch_pull_and_audit() {
        let root = std::env::temp_dir().join(format!(
            "g4u-ops-sync-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let remote_dir = root.join("remote.git");
        let repo_dir = root.join("repo");
        let other_dir = root.join("other");
        fs::create_dir_all(&repo_dir).unwrap();
        fs::create_dir_all(&remote_dir).unwrap();

        git(&remote_dir, &["init", "--bare", "-q", "-b", "main"]);
        git(&repo_dir, &["init", "-q", "-b", "main"]);
        git(&repo_dir, &["config", "user.email", "test@example.com"]);
        git(&repo_dir, &["config", "user.name", "Test"]);
        fs::write(repo_dir.join("a.txt"), "a\n").unwrap();
        git(&repo_dir, &["add", "."]);
        git(&repo_dir, &["commit", "-q", "-m", "init"]);
        git(
            &repo_dir,
            &["remote", "add", "origin", remote_dir.to_str().unwrap()],
        );

        let service = RepoService::new(root.join("state"));
        let summary = service.open(repo_dir.to_str().unwrap()).unwrap();

        let audit = service.push_audit(&summary.id).unwrap();
        assert!(audit
            .blockers
            .iter()
            .any(|item| item.kind == "protectedBranch"));
        assert!(service
            .push(&summary.id, Some("origin"), true, false)
            .is_err());
        service
            .push(&summary.id, Some("origin"), true, true)
            .unwrap();

        git(
            &root,
            &[
                "clone",
                "-q",
                remote_dir.to_str().unwrap(),
                other_dir.to_str().unwrap(),
            ],
        );
        git(&other_dir, &["config", "user.email", "other@example.com"]);
        git(&other_dir, &["config", "user.name", "Other"]);
        fs::write(other_dir.join("b.txt"), "b\n").unwrap();
        git(&other_dir, &["add", "."]);
        git(&other_dir, &["commit", "-q", "-m", "remote change"]);
        git(&other_dir, &["push", "-q", "origin", "main"]);

        service.fetch(&summary.id, None).unwrap();
        let behind = service
            .status(&summary.id)
            .unwrap()
            .upstream
            .unwrap()
            .behind;
        assert!(behind >= 1);
        service.pull(&summary.id).unwrap();
        assert!(repo_dir.join("b.txt").exists());

        fs::write(
            repo_dir.join("secret.txt"),
            "token = \"AKIA1234567890ABCDEF\"\n",
        )
        .unwrap();
        git(&repo_dir, &["add", "."]);
        git(&repo_dir, &["commit", "-q", "-m", "add secret"]);
        let audit = service.push_audit(&summary.id).unwrap();
        assert!(audit.blockers.iter().any(|item| item.kind == "awsKey"));
        assert!(service
            .push(&summary.id, Some("origin"), false, false)
            .is_err());

        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn activity_log_records_user_operation_commands() {
        let root = std::env::temp_dir().join(format!(
            "g4u-ops-activity-{}-{}",
            std::process::id(),
            now_ms()
        ));
        let repo_dir = root.join("repo");
        let state_dir = root.join("state");
        fs::create_dir_all(&repo_dir).unwrap();
        git(&repo_dir, &["init", "-q"]);
        git(&repo_dir, &["config", "user.email", "test@example.com"]);
        git(&repo_dir, &["config", "user.name", "Test"]);
        fs::write(repo_dir.join("a.txt"), "one\n").unwrap();

        let service = RepoService::new(state_dir);
        let summary = service.open(repo_dir.to_str().unwrap()).unwrap();

        g4u_core::begin_command_capture();
        service.stage(&summary.id, &[]).unwrap();
        let commands = g4u_core::finish_command_capture();
        assert!(!commands.is_empty());
        service.record_activity("stage", Some(summary.id.clone()), 7, commands, true, None);

        let entries = service.activity_log(10);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].feature, "stage");
        assert_eq!(entries[0].repo_id.as_deref(), Some(summary.id.as_str()));
        assert!(entries[0].repo_path.is_some());
        assert!(!entries[0].commands.is_empty());
        assert!(entries[0].commands.iter().all(|item| item.success));
        assert!(entries[0].commands[0].command.starts_with("git -C"));

        service.clear_activity();
        assert!(service.activity_log(10).is_empty());

        fs::remove_dir_all(&root).ok();
    }

    /// 造冲突仓库：uu 双方改 / ud 我删对方改 / du 对方删我改 / aa 双方新增。
    fn setup_conflict(root: &Path) -> (RepoService, RepoSummary) {
        let repo_dir = root.join("repo");
        let state_dir = root.join("state");
        fs::create_dir_all(&repo_dir).unwrap();
        git(&repo_dir, &["init", "-q", "-b", "main"]);
        git(&repo_dir, &["config", "user.email", "test@example.com"]);
        git(&repo_dir, &["config", "user.name", "Test"]);
        git(&repo_dir, &["config", "core.autocrlf", "false"]);

        fs::write(repo_dir.join("uu.txt"), "base uu\n").unwrap();
        fs::write(repo_dir.join("ud.txt"), "base ud\n").unwrap();
        fs::write(repo_dir.join("du.txt"), "base du\n").unwrap();
        git(&repo_dir, &["add", "."]);
        git(&repo_dir, &["commit", "-q", "-m", "base"]);

        git(&repo_dir, &["switch", "-q", "-c", "theirs"]);
        fs::write(repo_dir.join("uu.txt"), "theirs uu\n").unwrap();
        fs::write(repo_dir.join("ud.txt"), "theirs ud\n").unwrap();
        fs::remove_file(repo_dir.join("du.txt")).unwrap();
        fs::write(repo_dir.join("aa.txt"), "theirs aa\n").unwrap();
        git(&repo_dir, &["add", "."]);
        git(&repo_dir, &["commit", "-q", "-m", "theirs"]);

        git(&repo_dir, &["switch", "-q", "main"]);
        fs::write(repo_dir.join("uu.txt"), "ours uu\n").unwrap();
        fs::remove_file(repo_dir.join("ud.txt")).unwrap();
        fs::write(repo_dir.join("du.txt"), "ours du\n").unwrap();
        fs::write(repo_dir.join("aa.txt"), "ours aa\n").unwrap();
        git(&repo_dir, &["add", "."]);
        git(&repo_dir, &["commit", "-q", "-m", "ours"]);

        let service = RepoService::new(state_dir);
        let summary = service.open(repo_dir.to_str().unwrap()).unwrap();
        (service, summary)
    }

    #[test]
    fn conflict_session_resolves_finishes_and_journals() {
        let root = std::env::temp_dir().join(format!(
            "g4u-ops-conflict-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let (service, summary) = setup_conflict(&root);
        let id = summary.id.clone();

        let outcome = service.merge_branch(&id, "theirs").unwrap();
        assert!(!outcome.completed);
        assert_eq!(outcome.conflicts.len(), 4, "{:?}", outcome.conflicts);

        let overview = service.conflict_overview(&id).unwrap();
        assert_eq!(overview.mid_state, Some(g4u_model::MidState::Merge));
        assert_eq!(overview.entries.len(), 4);
        assert!(overview.theirs_author.is_some());
        let backup = overview.backup_ref.unwrap();
        assert!(backup.starts_with("refs/git4u/backup/"), "{backup}");
        // 同一 HEAD 再进向导复用同一个备份引用。
        assert_eq!(
            service
                .conflict_overview(&id)
                .unwrap()
                .backup_ref
                .as_deref(),
            Some(backup.as_str())
        );

        let sides = service.conflict_sides(&id, "uu.txt").unwrap();
        assert_eq!(sides.ours.as_deref(), Some("ours uu\n"));

        let resolve = |path: &str, mode: g4u_model::ResolveMode, content: Option<&str>| {
            service.conflict_resolve(g4u_model::ResolveRequest {
                repo_id: id.clone(),
                path: path.to_string(),
                mode,
                content: content.map(str::to_string),
            })
        };
        resolve("uu.txt", g4u_model::ResolveMode::Ours, None).unwrap();
        resolve("ud.txt", g4u_model::ResolveMode::Theirs, None).unwrap();
        resolve("du.txt", g4u_model::ResolveMode::Delete, None).unwrap();
        resolve("aa.txt", g4u_model::ResolveMode::BothOursFirst, None).unwrap();
        assert_eq!(
            fs::read_to_string(root.join("repo/aa.txt")).unwrap(),
            "ours aa\ntheirs aa\n"
        );

        let check = service.conflict_check(&id).unwrap();
        assert!(check.unresolved.is_empty(), "{:?}", check.unresolved);
        assert!(
            check.leftover_markers.is_empty(),
            "{:?}",
            check.leftover_markers
        );

        service.conflict_finish(&id, "merge: theirs\n").unwrap();
        let status = service.status(&id).unwrap();
        assert!(status.conflicts.is_empty());
        assert_eq!(status.mid_state, None);
        assert_eq!(service.log(&id, 10).unwrap()[0].parents.len(), 2);

        let journal = fs::read_to_string(root.join("state/journal.jsonl")).unwrap();
        assert!(journal.contains("\"op\":\"conflict.start\""), "{journal}");
        assert!(journal.contains("\"op\":\"conflict.resolve\""), "{journal}");
        assert!(journal.contains("\"op\":\"conflict.finish\""), "{journal}");
        assert!(journal.contains(&backup), "{journal}");
        assert!(service
            .backup_refs(&id)
            .unwrap()
            .iter()
            .any(|r| r.name == backup));

        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn conflict_abort_restores_pre_merge_state() {
        let root = std::env::temp_dir().join(format!(
            "g4u-ops-abort-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let (service, summary) = setup_conflict(&root);
        let id = summary.id.clone();

        assert!(service.conflict_overview(&id).is_err()); // 干净仓库没有向导
        let outcome = service.merge_branch(&id, "theirs").unwrap();
        assert!(!outcome.completed);

        service.conflict_overview(&id).unwrap();
        service.conflict_abort(&id).unwrap();
        let status = service.status(&id).unwrap();
        assert!(status.conflicts.is_empty());
        assert_eq!(status.mid_state, None);
        // abort 后现场恢复：工作区回到 ours 提交。
        assert_eq!(
            fs::read_to_string(root.join("repo/uu.txt")).unwrap(),
            "ours uu\n"
        );
        assert!(service.conflict_abort(&id).is_err()); // 没有中间态再放弃应报错

        let journal = fs::read_to_string(root.join("state/journal.jsonl")).unwrap();
        assert!(journal.contains("\"op\":\"conflict.abort\""), "{journal}");

        fs::remove_dir_all(&root).ok();
    }
}
