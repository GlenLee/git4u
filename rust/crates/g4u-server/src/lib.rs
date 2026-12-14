//! g4u-server — IPC 命令总线（Tauri command 薄壳）。
//! 只做参数转发与阻塞线程调度；所有 Git 语义在 g4u-ops。
//!
//! Tauri 的 `#[tauri::command]` 不能标在 crate 根模块的 pub 函数上（宏卫生限制），
//! 因此命令统一放在 `commands` 子模块。

use std::sync::Arc;
use std::time::Instant;

use g4u_model::G4uError;
use g4u_ops::{begin_command_capture, finish_command_capture, RepoService};

pub mod commands;

pub struct ServerState {
    pub service: Arc<RepoService>,
}

pub(crate) async fn blocking<T, F>(work: F) -> Result<T, G4uError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, G4uError> + Send + 'static,
{
    match tauri::async_runtime::spawn_blocking(work).await {
        Ok(result) => result,
        Err(err) => Err(G4uError::internal(format!("后台任务失败: {err}"))),
    }
}

/// 用户操作包装：只收集这一条命令执行期间的 git 调用并写操作日志。
/// 后台轮询、自动 Fetch、操作后的自动刷新仍走 `blocking`，因此不会进日志。
pub(crate) async fn blocking_logged<T, F>(
    logger: Arc<RepoService>,
    feature: &'static str,
    repo_id: Option<String>,
    work: F,
) -> Result<T, G4uError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, G4uError> + Send + 'static,
{
    match tauri::async_runtime::spawn_blocking(move || {
        begin_command_capture();
        let started = Instant::now();
        let result = work();
        let commands = finish_command_capture();
        let (success, error) = match &result {
            Ok(_) => (true, None),
            Err(err) => (
                false,
                Some((err.human.clone(), err.kind.code().to_string())),
            ),
        };
        logger.record_activity(
            feature,
            repo_id,
            started.elapsed().as_millis() as u64,
            commands,
            success,
            error,
        );
        result
    })
    .await
    {
        Ok(result) => result,
        Err(err) => Err(G4uError::internal(format!("后台任务失败: {err}"))),
    }
}
