//! Tauri command 定义（必须位于子模块，见 crate 文档）。

use g4u_model::{
    ActivityEntry, AppInfo, BackupRef, BranchListing, CommitDetail, CommitSummary, ConflictCheck,
    ConflictOverview, ConflictSides, CredentialEntry, CredentialInput, CredentialValidation,
    EnvReport, EolReport, ErrorKind, FileDiff, FileImageDiff, FilePreview, G4uError, GitignoreFile,
    IgnoreMatch, LargeFile, LockReport, MergeOutcome, ObjectStats, Oid, ProxyEntry, ProxyInput,
    PushAuditReport, ReflogEntry, RemoteInfo, RepoRefresh, RepoSettings, RepoStatus, RepoSummary,
    ResolveRequest, SecretFinding, SettingsScope, SettingsView, UndoPlan,
};
use tauri::{Manager, State};

use crate::{blocking, blocking_logged, ServerState};

macro_rules! logged {
    ($state:expr, $feature:expr, $repo:expr, |$service:ident| $body:expr) => {{
        let $service = $state.service.clone();
        let __logger = $service.clone();
        blocking_logged(__logger, $feature, $repo, move || $body)
    }};
}

#[tauri::command]
pub async fn app_info(
    state: State<'_, ServerState>,
    app: tauri::AppHandle,
) -> Result<AppInfo, G4uError> {
    let version = app.package_info().version.to_string();
    let service = state.service.clone();
    blocking(move || Ok(service.app_info(version))).await
}

#[tauri::command]
pub async fn repo_list(state: State<'_, ServerState>) -> Result<Vec<RepoSummary>, G4uError> {
    let service = state.service.clone();
    blocking(move || Ok(service.list())).await
}

#[tauri::command]
pub async fn repo_summary(
    state: State<'_, ServerState>,
    repo_id: String,
) -> Result<RepoSummary, G4uError> {
    let service = state.service.clone();
    blocking(move || service.summary(&repo_id)).await
}

#[tauri::command]
pub async fn repo_open(
    state: State<'_, ServerState>,
    path: String,
) -> Result<RepoSummary, G4uError> {
    logged!(state, "open", None, |service| service.open(&path)).await
}

#[tauri::command]
pub async fn repo_clone(
    state: State<'_, ServerState>,
    url: String,
    dest: String,
) -> Result<RepoSummary, G4uError> {
    logged!(state, "clone", None, |service| service
        .clone_repo(&url, &dest))
    .await
}

#[tauri::command]
pub async fn repo_remove(state: State<'_, ServerState>, repo_id: String) -> Result<(), G4uError> {
    logged!(state, "remove", Some(repo_id.clone()), |service| service
        .remove(&repo_id))
    .await
}

#[tauri::command]
pub async fn repo_status(
    state: State<'_, ServerState>,
    repo_id: String,
    quiet: Option<bool>,
) -> Result<RepoStatus, G4uError> {
    if quiet == Some(true) {
        let service = state.service.clone();
        return blocking(move || service.status(&repo_id)).await;
    }
    logged!(state, "status", Some(repo_id.clone()), |service| service
        .status(&repo_id))
    .await
}

#[tauri::command]
pub async fn repo_log(
    state: State<'_, ServerState>,
    repo_id: String,
    limit: Option<u32>,
    quiet: Option<bool>,
) -> Result<Vec<CommitSummary>, G4uError> {
    let limit = limit.unwrap_or(500) as usize;
    if quiet == Some(true) {
        let service = state.service.clone();
        return blocking(move || service.log(&repo_id, limit)).await;
    }
    logged!(state, "log", Some(repo_id.clone()), |service| service
        .log(&repo_id, limit))
    .await
}

#[tauri::command]
pub async fn repo_branches(
    state: State<'_, ServerState>,
    repo_id: String,
    quiet: Option<bool>,
) -> Result<BranchListing, G4uError> {
    if quiet == Some(true) {
        let service = state.service.clone();
        return blocking(move || service.branches(&repo_id)).await;
    }
    logged!(state, "branches", Some(repo_id.clone()), |service| service
        .branches(&repo_id))
    .await
}

#[tauri::command]
pub async fn repo_refresh(
    state: State<'_, ServerState>,
    repo_id: String,
    quiet: Option<bool>,
) -> Result<RepoRefresh, G4uError> {
    if quiet == Some(true) {
        let service = state.service.clone();
        return blocking(move || service.refresh(&repo_id)).await;
    }
    logged!(state, "refresh", Some(repo_id.clone()), |service| service
        .refresh(&repo_id))
    .await
}

#[tauri::command]
pub async fn repo_diff(
    state: State<'_, ServerState>,
    repo_id: String,
    path: String,
    staged: bool,
    quiet: Option<bool>,
) -> Result<FileDiff, G4uError> {
    if quiet == Some(true) {
        let service = state.service.clone();
        return blocking(move || service.diff(&repo_id, &path, staged)).await;
    }
    logged!(state, "diff", Some(repo_id.clone()), |service| service
        .diff(&repo_id, &path, staged))
    .await
}

#[tauri::command]
pub async fn repo_gitignore(
    state: State<'_, ServerState>,
    repo_id: String,
) -> Result<GitignoreFile, G4uError> {
    logged!(state, "gitignore.read", Some(repo_id.clone()), |service| {
        service.gitignore(&repo_id)
    })
    .await
}

#[tauri::command]
pub async fn repo_write_gitignore(
    state: State<'_, ServerState>,
    repo_id: String,
    content: String,
    append: bool,
) -> Result<(), G4uError> {
    logged!(state, "gitignore.write", Some(repo_id.clone()), |service| {
        service.write_gitignore(&repo_id, &content, append)
    })
    .await
}

#[tauri::command]
pub async fn repo_files(
    state: State<'_, ServerState>,
    repo_id: String,
) -> Result<Vec<String>, G4uError> {
    logged!(state, "files", Some(repo_id.clone()), |service| service
        .files(&repo_id))
    .await
}

#[tauri::command]
pub async fn repo_file_preview(
    state: State<'_, ServerState>,
    repo_id: String,
    path: String,
) -> Result<FilePreview, G4uError> {
    logged!(state, "preview", Some(repo_id.clone()), |service| service
        .file_preview(&repo_id, &path))
    .await
}

#[tauri::command]
pub async fn repo_tree_files(
    state: State<'_, ServerState>,
    repo_id: String,
    revision: String,
) -> Result<Vec<String>, G4uError> {
    logged!(state, "tree", Some(repo_id.clone()), |service| service
        .tree_files(&repo_id, &revision))
    .await
}

#[tauri::command]
pub async fn repo_ref_file_preview(
    state: State<'_, ServerState>,
    repo_id: String,
    revision: String,
    path: String,
) -> Result<FilePreview, G4uError> {
    logged!(state, "refPreview", Some(repo_id.clone()), |service| {
        service.ref_file_preview(&repo_id, &revision, &path)
    })
    .await
}

#[tauri::command]
pub async fn repo_file_image(
    state: State<'_, ServerState>,
    repo_id: String,
    path: String,
) -> Result<Option<String>, G4uError> {
    logged!(state, "image", Some(repo_id.clone()), |service| service
        .file_image(&repo_id, &path))
    .await
}

#[tauri::command]
pub async fn repo_file_image_diff(
    state: State<'_, ServerState>,
    repo_id: String,
    path: String,
    staged: bool,
) -> Result<FileImageDiff, G4uError> {
    logged!(state, "imageDiff", Some(repo_id.clone()), |service| service
        .file_image_diff(&repo_id, &path, staged))
    .await
}

#[tauri::command]
pub async fn repo_large_files(
    state: State<'_, ServerState>,
    repo_id: String,
    limit: usize,
) -> Result<Vec<LargeFile>, G4uError> {
    logged!(state, "large", Some(repo_id.clone()), |service| service
        .large_files(&repo_id, limit))
    .await
}

#[tauri::command]
pub async fn repo_backup_refs(
    state: State<'_, ServerState>,
    repo_id: String,
) -> Result<Vec<BackupRef>, G4uError> {
    logged!(state, "backups", Some(repo_id.clone()), |service| service
        .backup_refs(&repo_id))
    .await
}

#[tauri::command]
pub async fn repo_check_ignore(
    state: State<'_, ServerState>,
    repo_id: String,
    path: String,
) -> Result<Option<IgnoreMatch>, G4uError> {
    logged!(state, "ignore", Some(repo_id.clone()), |service| service
        .ignore_check(&repo_id, &path))
    .await
}

#[tauri::command]
pub async fn repo_eol_report(
    state: State<'_, ServerState>,
    repo_id: String,
) -> Result<EolReport, G4uError> {
    logged!(state, "eol", Some(repo_id.clone()), |service| service
        .eol_report(&repo_id))
    .await
}

#[tauri::command]
pub async fn repo_object_stats(
    state: State<'_, ServerState>,
    repo_id: String,
) -> Result<ObjectStats, G4uError> {
    logged!(state, "objects", Some(repo_id.clone()), |service| service
        .object_stats(&repo_id))
    .await
}

#[tauri::command]
pub async fn repo_fsck(state: State<'_, ServerState>, repo_id: String) -> Result<String, G4uError> {
    logged!(state, "fsck", Some(repo_id.clone()), |service| service
        .fsck(&repo_id))
    .await
}

#[tauri::command]
pub async fn repo_reflog(
    state: State<'_, ServerState>,
    repo_id: String,
    limit: usize,
) -> Result<Vec<ReflogEntry>, G4uError> {
    logged!(state, "reflog", Some(repo_id.clone()), |service| service
        .reflog(&repo_id, limit))
    .await
}

#[tauri::command]
pub async fn repo_lock_report(
    state: State<'_, ServerState>,
    repo_id: String,
) -> Result<LockReport, G4uError> {
    logged!(state, "locks", Some(repo_id.clone()), |service| service
        .lock_report(&repo_id))
    .await
}

#[tauri::command]
pub async fn repo_env_report(
    state: State<'_, ServerState>,
    repo_id: String,
) -> Result<EnvReport, G4uError> {
    logged!(state, "env", Some(repo_id.clone()), |service| service
        .env_report(&repo_id))
    .await
}

#[tauri::command]
pub async fn repo_secret_scan(
    state: State<'_, ServerState>,
    repo_id: String,
    limit: usize,
) -> Result<Vec<SecretFinding>, G4uError> {
    logged!(state, "secrets", Some(repo_id.clone()), |service| service
        .secret_scan(&repo_id, limit))
    .await
}

#[tauri::command]
pub async fn repo_commit_detail(
    state: State<'_, ServerState>,
    repo_id: String,
    oid: String,
) -> Result<CommitDetail, G4uError> {
    logged!(state, "commitDetail", Some(repo_id.clone()), |service| {
        service.commit_detail(&repo_id, &oid)
    })
    .await
}

#[tauri::command]
pub async fn index_stage(
    state: State<'_, ServerState>,
    repo_id: String,
    paths: Vec<String>,
) -> Result<(), G4uError> {
    logged!(state, "stage", Some(repo_id.clone()), |service| service
        .stage(&repo_id, &paths))
    .await
}

#[tauri::command]
pub async fn index_unstage(
    state: State<'_, ServerState>,
    repo_id: String,
    paths: Vec<String>,
) -> Result<(), G4uError> {
    logged!(state, "unstage", Some(repo_id.clone()), |service| service
        .unstage(&repo_id, &paths))
    .await
}

#[tauri::command]
pub async fn commit_create(
    state: State<'_, ServerState>,
    repo_id: String,
    message: String,
    amend: bool,
    run_hooks: bool,
) -> Result<Oid, G4uError> {
    logged!(state, "commit", Some(repo_id.clone()), |service| service
        .commit(&repo_id, &message, amend, run_hooks))
    .await
}

#[tauri::command]
pub async fn repo_undo_last(
    state: State<'_, ServerState>,
    repo_id: String,
    expected_after: String,
) -> Result<Option<Oid>, G4uError> {
    logged!(state, "undoLast", Some(repo_id.clone()), |service| service
        .undo_last(&repo_id, &expected_after))
    .await
}

#[tauri::command]
pub async fn repo_undo_to(
    state: State<'_, ServerState>,
    repo_id: String,
    target_oid: String,
    dry_run: bool,
) -> Result<UndoPlan, G4uError> {
    logged!(state, "undoTo", Some(repo_id.clone()), |service| service
        .undo_to(&repo_id, &target_oid, dry_run))
    .await
}

#[tauri::command]
pub async fn branch_checkout(
    state: State<'_, ServerState>,
    repo_id: String,
    name: String,
) -> Result<(), G4uError> {
    logged!(state, "checkout", Some(repo_id.clone()), |service| service
        .checkout_branch(&repo_id, &name))
    .await
}

#[tauri::command]
pub async fn branch_create(
    state: State<'_, ServerState>,
    repo_id: String,
    name: String,
    start: Option<String>,
    checkout: bool,
) -> Result<(), G4uError> {
    logged!(state, "branchCreate", Some(repo_id.clone()), |service| {
        service.create_branch(&repo_id, &name, start.as_deref(), checkout)
    })
    .await
}

#[tauri::command]
pub async fn repo_settings(
    state: State<'_, ServerState>,
    repo_id: Option<String>,
) -> Result<SettingsView, G4uError> {
    let service = state.service.clone();
    blocking(move || Ok(service.settings(repo_id.as_deref()))).await
}

#[tauri::command]
pub async fn repo_save_settings(
    state: State<'_, ServerState>,
    scope: SettingsScope,
    repo_id: Option<String>,
    settings: RepoSettings,
) -> Result<SettingsView, G4uError> {
    let service = state.service.clone();
    blocking(move || service.save_settings(scope, repo_id.as_deref(), settings)).await
}

#[tauri::command]
pub async fn repo_remotes(
    state: State<'_, ServerState>,
    repo_id: String,
) -> Result<Vec<RemoteInfo>, G4uError> {
    logged!(state, "remotes", Some(repo_id.clone()), |service| service
        .remotes(&repo_id))
    .await
}

#[tauri::command]
pub async fn repo_fetch(
    state: State<'_, ServerState>,
    repo_id: String,
    remote: Option<String>,
    quiet: Option<bool>,
) -> Result<(), G4uError> {
    if quiet == Some(true) {
        let service = state.service.clone();
        return blocking(move || service.fetch(&repo_id, remote.as_deref())).await;
    }
    logged!(state, "fetch", Some(repo_id.clone()), |service| service
        .fetch(&repo_id, remote.as_deref()))
    .await
}

#[tauri::command]
pub async fn repo_pull(state: State<'_, ServerState>, repo_id: String) -> Result<(), G4uError> {
    logged!(state, "pull", Some(repo_id.clone()), |service| service
        .pull(&repo_id))
    .await
}

#[tauri::command]
pub async fn repo_push_audit(
    state: State<'_, ServerState>,
    repo_id: String,
) -> Result<PushAuditReport, G4uError> {
    logged!(state, "pushAudit", Some(repo_id.clone()), |service| service
        .push_audit(&repo_id))
    .await
}

#[tauri::command]
pub async fn repo_push(
    state: State<'_, ServerState>,
    repo_id: String,
    remote: Option<String>,
    set_upstream: bool,
    allow_risky: bool,
) -> Result<(), G4uError> {
    logged!(state, "push", Some(repo_id.clone()), |service| service
        .push(&repo_id, remote.as_deref(), set_upstream, allow_risky))
    .await
}

#[tauri::command]
pub async fn credential_list(
    state: State<'_, ServerState>,
) -> Result<Vec<CredentialEntry>, G4uError> {
    let service = state.service.clone();
    blocking(move || Ok(service.credentials())).await
}

#[tauri::command]
pub async fn credential_save(
    state: State<'_, ServerState>,
    input: CredentialInput,
) -> Result<CredentialEntry, G4uError> {
    let service = state.service.clone();
    blocking(move || service.save_credential(input)).await
}

#[tauri::command]
pub async fn credential_delete(state: State<'_, ServerState>, id: String) -> Result<(), G4uError> {
    let service = state.service.clone();
    blocking(move || service.delete_credential(&id)).await
}

#[tauri::command]
pub async fn credential_validate(
    state: State<'_, ServerState>,
    repo_id: String,
    id: String,
) -> Result<CredentialValidation, G4uError> {
    logged!(
        state,
        "credentialValidate",
        Some(repo_id.clone()),
        |service| service.validate_credential(&repo_id, &id)
    )
    .await
}

#[tauri::command]
pub async fn settings_save_proxy(
    state: State<'_, ServerState>,
    input: ProxyInput,
) -> Result<Vec<ProxyEntry>, G4uError> {
    let service = state.service.clone();
    blocking(move || service.save_proxy(input)).await
}

#[tauri::command]
pub async fn settings_reset(state: State<'_, ServerState>) -> Result<SettingsView, G4uError> {
    let service = state.service.clone();
    blocking(move || service.reset_settings()).await
}

#[tauri::command]
pub async fn settings_delete_proxy(
    state: State<'_, ServerState>,
    id: String,
) -> Result<Vec<ProxyEntry>, G4uError> {
    let service = state.service.clone();
    blocking(move || service.delete_proxy(&id)).await
}

#[tauri::command]
pub async fn repo_cleanup_backups(
    state: State<'_, ServerState>,
    repo_id: String,
) -> Result<usize, G4uError> {
    logged!(state, "cleanupBackups", Some(repo_id.clone()), |service| {
        service.cleanup_backups(&repo_id)
    })
    .await
}

#[tauri::command]
pub async fn activity_log(
    state: State<'_, ServerState>,
    limit: Option<u32>,
) -> Result<Vec<ActivityEntry>, G4uError> {
    let service = state.service.clone();
    let limit = limit.unwrap_or(300) as usize;
    blocking(move || Ok(service.activity_log(limit))).await
}

#[tauri::command]
pub async fn activity_clear(state: State<'_, ServerState>) -> Result<(), G4uError> {
    let service = state.service.clone();
    blocking(move || {
        service.clear_activity();
        Ok(())
    })
    .await
}

// ---------------------------------------------------------------------------
// 冲突处理向导
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn repo_conflict_overview(
    state: State<'_, ServerState>,
    repo_id: String,
) -> Result<ConflictOverview, G4uError> {
    let service = state.service.clone();
    blocking(move || service.conflict_overview(&repo_id)).await
}

#[tauri::command]
pub async fn repo_conflict_sides(
    state: State<'_, ServerState>,
    repo_id: String,
    path: String,
) -> Result<ConflictSides, G4uError> {
    let service = state.service.clone();
    blocking(move || service.conflict_sides(&repo_id, &path)).await
}

#[tauri::command]
pub async fn repo_conflict_check(
    state: State<'_, ServerState>,
    repo_id: String,
) -> Result<ConflictCheck, G4uError> {
    let service = state.service.clone();
    blocking(move || service.conflict_check(&repo_id)).await
}

#[tauri::command]
pub async fn repo_conflict_resolve(
    state: State<'_, ServerState>,
    request: ResolveRequest,
) -> Result<(), G4uError> {
    let service = state.service.clone();
    blocking(move || service.conflict_resolve(request)).await
}

#[tauri::command]
pub async fn repo_conflict_finish(
    state: State<'_, ServerState>,
    repo_id: String,
    message: String,
) -> Result<(), G4uError> {
    let service = state.service.clone();
    blocking(move || service.conflict_finish(&repo_id, &message)).await
}

#[tauri::command]
pub async fn repo_conflict_abort(
    state: State<'_, ServerState>,
    repo_id: String,
) -> Result<(), G4uError> {
    let service = state.service.clone();
    blocking(move || service.conflict_abort(&repo_id)).await
}

#[tauri::command]
pub async fn repo_merge_branch(
    state: State<'_, ServerState>,
    repo_id: String,
    name: String,
) -> Result<MergeOutcome, G4uError> {
    let service = state.service.clone();
    blocking(move || service.merge_branch(&repo_id, &name)).await
}

fn push_query_param(params: &mut Vec<String>, key: &str, value: Option<&str>) {
    let Some(value) = value else { return };
    if value.is_empty()
        || value.len() > 64
        || !value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return;
    }
    params.push(format!("{key}={value}"));
}

#[tauri::command]
pub async fn open_settings_window(
    app: tauri::AppHandle,
    repo_id: Option<String>,
    title: Option<String>,
    section: Option<String>,
    credential: Option<String>,
) -> Result<(), String> {
    let mut params = Vec::new();
    push_query_param(&mut params, "repo", repo_id.as_deref());
    push_query_param(&mut params, "section", section.as_deref());
    push_query_param(&mut params, "credential", credential.as_deref());
    // 每次打开都换一个 hash，已打开的设置窗口才能重新应用深链（例如再次更新同一凭证）。
    let focus = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis())
        .unwrap_or(0);
    params.push(format!("focus={focus}"));
    let query = format!("?{}", params.join("&"));

    if let Some(existing) = app.get_webview_window("settings") {
        if let Some(title) = title.as_deref() {
            let _ = existing.set_title(title);
        }
        if !query.is_empty() {
            let _ = existing.eval(format!(
                "window.location.hash = '#/settings-window{query}';"
            ));
        }
        let _ = existing.set_focus();
        return Ok(());
    }

    tauri::WebviewWindowBuilder::new(
        &app,
        "settings",
        tauri::WebviewUrl::App(format!("index.html#/settings-window{query}").into()),
    )
    .title(title.unwrap_or_else(|| "Git4U 设置".into()))
    .inner_size(1000.0, 720.0)
    .min_inner_size(900.0, 600.0)
    .center()
    .build()
    .map_err(|err| err.to_string())?;
    Ok(())
}

#[tauri::command]
pub fn close_settings_window(window: tauri::Window) -> Result<(), String> {
    window.close().map_err(|err| err.to_string())
}

/// 只接受 http / https 的外部链接；用于「获取 Token」等一键打开浏览器。
fn external_url(raw: &str) -> Result<String, G4uError> {
    let parsed = url::Url::parse(raw.trim())
        .map_err(|_| G4uError::new(ErrorKind::CommandFailed, "链接格式不正确。"))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(G4uError::new(
            ErrorKind::CommandFailed,
            "只允许打开 http / https 链接。",
        ));
    }
    Ok(parsed.to_string())
}

#[tauri::command]
pub fn open_external_url(url: String) -> Result<(), G4uError> {
    let target = external_url(&url)?;
    #[cfg(target_os = "windows")]
    let spawned = std::process::Command::new("rundll32")
        .args(["url.dll,FileProtocolHandler", &target])
        .spawn();
    #[cfg(target_os = "macos")]
    let spawned = std::process::Command::new("open").arg(&target).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let spawned = std::process::Command::new("xdg-open").arg(&target).spawn();
    spawned.map_err(|err| G4uError::internal(format!("无法打开浏览器: {err}")))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn external_url_rejects_non_http_schemes() {
        assert_eq!(
            external_url(" https://github.com/settings/tokens ").unwrap(),
            "https://github.com/settings/tokens"
        );
        assert!(external_url("http://example.com/a").is_ok());
        for raw in [
            "javascript:alert(1)",
            "file:///C:/Windows/win.ini",
            "ftp://example.com",
            "not a url",
        ] {
            assert!(external_url(raw).is_err(), "{raw}");
        }
    }
}
