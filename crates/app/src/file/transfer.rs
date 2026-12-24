use std::{
    collections::HashMap,
    fmt, io,
    path::{Path, PathBuf},
    sync::{
        Arc, LazyLock, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use async_walkdir::{Filtering, WalkDir};
use log::*;
use serde::Serialize;
use tokio::{
    fs,
    io::{AsyncReadExt, AsyncWriteExt},
};
use tokio_stream::StreamExt;
use uuid::Uuid;

use crate::{
    file::norm_abs_path,
    utils::{errors::ServiceError, paths::is_protected_system_path},
};

/// Granularity of the copy loop: cancel checks and progress updates happen
/// once per chunk, so a single huge file still shows a moving percentage.
const COPY_CHUNK_SIZE: usize = 1024 * 1024;

/// How long finished jobs stay queryable so a client can resolve their
/// final state after they leave the running list. Nothing but a short
/// window: they are never returned by the list endpoint.
const FINISHED_JOB_TTL: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferKind {
    Copy,
    Move,
    Delete,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferState {
    Running,
    Done,
    Failed,
    Cancelled,
}

impl fmt::Display for TransferState {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match *self {
            Self::Running => write!(f, "running"),
            Self::Done => write!(f, "done"),
            Self::Failed => write!(f, "failed"),
            Self::Cancelled => write!(f, "cancelled"),
        }
    }
}

#[derive(Debug)]
pub struct TransferJob {
    pub id: String,
    pub channel_id: i32,
    pub user_id: i32,
    pub kind: TransferKind,
    pub source: PathBuf,
    pub target: Option<PathBuf>,
    pub total_bytes: u64,
    pub total_items: u64,
    pub done_bytes: AtomicU64,
    pub done_items: AtomicU64,
    pub current_file: Mutex<String>,
    pub state: Mutex<TransferState>,
    pub message: Mutex<String>,
    pub recursive: bool,
    pub cancel: Arc<AtomicBool>,
    pub started: Instant,
}

#[derive(Serialize)]
pub struct TransferSnapshot {
    pub id: String,
    pub kind: TransferKind,
    pub source: String,
    pub target: Option<String>,
    pub state: TransferState,
    pub recursive: bool,
    pub total_bytes: u64,
    pub done_bytes: u64,
    pub total_items: u64,
    pub done_items: u64,
    pub current_file: String,
    pub elapsed_seconds: f64,
    pub message: String,
}

impl TransferSnapshot {
    fn from_job(job: &TransferJob) -> Self {
        let state = *lock_state(&job.state);

        Self {
            id: job.id.clone(),
            kind: job.kind,
            source: job.source.to_string_lossy().replace('\\', "/"),
            target: job
                .target
                .as_ref()
                .map(|target| target.to_string_lossy().replace('\\', "/")),
            state,
            recursive: job.recursive,
            total_bytes: job.total_bytes,
            done_bytes: job.done_bytes.load(Ordering::SeqCst),
            total_items: job.total_items,
            done_items: job.done_items.load(Ordering::SeqCst),
            current_file: lock_state(&job.current_file).clone(),
            elapsed_seconds: job.started.elapsed().as_secs_f64(),
            message: lock_state(&job.message).clone(),
        }
    }
}

fn lock_state<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

static TRANSFERS: LazyLock<Mutex<HashMap<String, Arc<TransferJob>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Errors inside a job: cancellation stops the work quietly, everything
/// else fails the job with a user-facing message.
#[derive(Debug)]
enum JobError {
    Cancelled,
    Failed(ServiceError),
}

impl From<io::Error> for JobError {
    fn from(error: io::Error) -> Self {
        Self::Failed(ServiceError::BadRequest(error.to_string()))
    }
}

impl From<ServiceError> for JobError {
    fn from(error: ServiceError) -> Self {
        Self::Failed(error)
    }
}

async fn register_job(job: Arc<TransferJob>) {
    let mut transfers = lock_state(&TRANSFERS);
    prune_jobs(&mut transfers);
    transfers.insert(job.id.clone(), job);
}

/// Drop finished jobs that are older than the TTL.
fn prune_jobs(transfers: &mut HashMap<String, Arc<TransferJob>>) {
    transfers.retain(|_, job| {
        let state = *job.state.lock().unwrap_or_else(PoisonError::into_inner);

        if state == TransferState::Running {
            return true;
        }

        job.started.elapsed() < FINISHED_JOB_TTL
    });
}

/// Snapshot of one job of the given channel, or an error when the id is
/// unknown or belongs to another channel.
pub async fn transfer_snapshot(
    id: &str,
    channel_id: i32,
) -> Result<TransferSnapshot, ServiceError> {
    let transfers = lock_state(&TRANSFERS);
    let job = transfers
        .get(id)
        .ok_or_else(|| ServiceError::NotFound("Transfer not found".to_string()))?;

    if job.channel_id != channel_id {
        return Err(ServiceError::NotFound("Transfer not found".to_string()));
    }

    Ok(TransferSnapshot::from_job(job))
}

/// Snapshots of the running jobs of the given channel. Finished jobs are
/// deliberately not returned: they are only meant as short-lived feedback
/// in the client that started them, not as a history that reappears on
/// every refresh.
pub async fn transfer_snapshots(channel_id: i32) -> Vec<TransferSnapshot> {
    let snapshots: Vec<TransferSnapshot> = {
        let transfers = lock_state(&TRANSFERS);
        transfers
            .values()
            .filter(|job| {
                job.channel_id == channel_id && *lock_state(&job.state) == TransferState::Running
            })
            .map(|job| TransferSnapshot::from_job(job))
            .collect()
    };

    snapshots
}

/// Request cancellation. Running work checks the flag between chunks and
/// files; finished jobs ignore it.
pub async fn cancel_transfer(id: &str, user_id: i32) -> Result<(), ServiceError> {
    let transfers = lock_state(&TRANSFERS);
    let job = transfers
        .get(id)
        .ok_or_else(|| ServiceError::NotFound("Transfer not found".to_string()))?;

    if job.user_id != user_id {
        return Err(ServiceError::Forbidden(
            "Forbidden for transfer".to_string(),
        ));
    }

    job.cancel.store(true, Ordering::SeqCst);

    Ok(())
}

fn is_cancelled(job: &TransferJob) -> bool {
    job.cancel.load(Ordering::SeqCst)
}

fn finish_job(job: &TransferJob, result: Result<(), JobError>) {
    let mut state = lock_state(&job.state);
    let mut message = lock_state(&job.message);

    match result {
        Ok(()) => {
            *state = TransferState::Done;
            *message = String::new();
        }
        Err(JobError::Cancelled) => {
            *state = TransferState::Cancelled;
            *message = "Cancelled".to_string();
        }
        Err(JobError::Failed(error)) => {
            *state = TransferState::Failed;
            *message = error.to_string();
        }
    }

    let kind_label = match job.kind {
        TransferKind::Copy => "copy",
        TransferKind::Move => "move",
        TransferKind::Delete => "delete",
    };

    info!(
        "transfer {kind_label} of {} finished: {}",
        job.source.to_string_lossy(),
        *state
    );
}

/// Count files, folders and bytes below `source` for the progress bar.
/// Hidden and protected directories are not traversed. A file source is
/// counted directly, since a walk cannot open it as a directory.
async fn measure_tree(source: &Path) -> Result<(u64, u64), ServiceError> {
    let metadata = fs::metadata(source)
        .await
        .map_err(|error| ServiceError::BadRequest(error.to_string()))?;

    if !metadata.is_dir() {
        return Ok((metadata.len(), 1));
    }

    let mut entries = WalkDir::new(source).filter(|entry| async move {
        if let Ok(file_type) = entry.file_type().await
            && file_type.is_dir()
            && (entry.file_name().to_string_lossy().starts_with('.')
                || is_protected_system_path(&entry.path()))
        {
            return Filtering::IgnoreDir;
        }

        Filtering::Continue
    });

    let mut total_bytes = 0_u64;
    let mut total_items = 0_u64;

    while let Some(entry) = entries.next().await {
        let entry = entry.map_err(|error| ServiceError::BadRequest(error.to_string()))?;

        if entry.path() == source {
            continue;
        }

        total_items += 1;

        if entry
            .file_type()
            .await
            .is_ok_and(|file_type| file_type.is_file())
        {
            let size = entry
                .metadata()
                .await
                .map(|metadata| metadata.len())
                .unwrap_or_default();

            total_bytes += size;
        }
    }

    Ok((total_bytes, total_items))
}

/// Copy one file in chunks, updating progress and honoring cancellation.
/// Returns `Ok(false)` when the copy was interrupted.
async fn copy_file_progress(
    source: &Path,
    target: &Path,
    job: &TransferJob,
) -> Result<bool, JobError> {
    *lock_state(&job.current_file) = source
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string();

    let mut reader = fs::File::open(source).await?;
    let mut writer = fs::File::create(target).await?;
    let mut buffer = vec![0_u8; COPY_CHUNK_SIZE];

    loop {
        if is_cancelled(job) {
            return Ok(false);
        }

        let read = reader.read(&mut buffer).await?;

        if read == 0 {
            break;
        }

        writer.write_all(&buffer[..read]).await?;
        job.done_bytes.fetch_add(read as u64, Ordering::SeqCst);
    }

    writer.flush().await?;

    Ok(true)
}

/// Remove the partial result of an interrupted copy or move.
async fn cleanup_partial_target(target: &Path) {
    let result = if target.is_dir() {
        fs::remove_dir_all(target).await
    } else {
        fs::remove_file(target).await
    };

    if let Err(error) = result {
        warn!("Cannot clean up partial transfer target {target:?}: {error}");
    }
}

async fn run_copy(job: Arc<TransferJob>, source: PathBuf, target: PathBuf) {
    let result = copy_tree(&job, &source, &target).await;

    if matches!(result, Err(JobError::Cancelled)) {
        cleanup_partial_target(&target).await;
    }

    finish_job(&job, result);
}

/// Recursively copy `source` to `target` with per-chunk progress. The
/// target is always the final destination path: a file path for a single
/// file, the copied root folder for a tree.
async fn copy_tree(job: &TransferJob, source: &Path, target: &Path) -> Result<(), JobError> {
    if source.is_file() {
        if !copy_file_progress(source, target, job).await? {
            return Err(JobError::Cancelled);
        }

        job.done_items.fetch_add(1, Ordering::SeqCst);

        return Ok(());
    }

    fs::create_dir_all(target).await?;

    let mut stack = vec![(source.to_path_buf(), target.to_path_buf())];

    while let Some((source_dir, target_dir)) = stack.pop() {
        let mut entries = fs::read_dir(&source_dir).await?;

        while let Some(entry) = entries.next_entry().await? {
            if is_cancelled(job) {
                return Err(JobError::Cancelled);
            }

            let entry_path = entry.path();
            let entry_target = target_dir.join(entry.file_name());

            if entry.file_type().await?.is_dir() {
                fs::create_dir_all(&entry_target).await?;

                stack.push((entry_path, entry_target));
            } else {
                if !copy_file_progress(&entry_path, &entry_target, job).await? {
                    return Err(JobError::Cancelled);
                }

                job.done_items.fetch_add(1, Ordering::SeqCst);
            }
        }
    }

    Ok(())
}

async fn run_move(job: Arc<TransferJob>, source: PathBuf, target: PathBuf) {
    // Same filesystem: an atomic rename is instant and needs no progress.
    if fs::rename(&source, &target).await.is_ok() {
        job.done_bytes.store(job.total_bytes, Ordering::SeqCst);
        job.done_items.store(job.total_items, Ordering::SeqCst);

        finish_job(&job, Ok(()));

        return;
    }

    // Cross-device: copy with progress, then remove the source.
    let result = copy_tree(&job, &source, &target).await;

    match result {
        Err(JobError::Cancelled) => {
            cleanup_partial_target(&target).await;
            finish_job(&job, Err(JobError::Cancelled));
        }
        Err(error) => {
            cleanup_partial_target(&target).await;
            finish_job(&job, Err(error));
        }
        Ok(()) => {
            let removal = if source.is_dir() {
                fs::remove_dir_all(&source).await
            } else {
                fs::remove_file(&source).await
            };

            let result = removal
                .map_err(|error| JobError::Failed(ServiceError::BadRequest(error.to_string())));

            finish_job(&job, result);
        }
    }
}

/// Delete files and folders bottom-up so progress reflects every removed
/// item. A non-recursive folder delete fails when the folder is not empty,
/// like the synchronous endpoint.
async fn run_delete(job: Arc<TransferJob>, source: PathBuf) {
    let result = delete_tree(&job, &source).await;

    finish_job(&job, result);
}

async fn delete_tree(job: &TransferJob, source: &Path) -> Result<(), JobError> {
    if source.is_file() {
        if is_cancelled(job) {
            return Err(JobError::Cancelled);
        }

        let size = fs::metadata(source)
            .await
            .map(|metadata| metadata.len())
            .unwrap_or_default();

        fs::remove_file(source).await?;
        job.done_bytes.fetch_add(size, Ordering::SeqCst);
        job.done_items.fetch_add(1, Ordering::SeqCst);

        return Ok(());
    }

    if !job.recursive {
        let mut entries = fs::read_dir(source).await?;

        if entries.next_entry().await?.is_some() {
            return Err(JobError::Failed(ServiceError::BadRequest(
                "Delete folder failed! (Folder must be empty)".into(),
            )));
        }

        fs::remove_dir(source).await?;
        job.done_items.fetch_add(1, Ordering::SeqCst);

        return Ok(());
    }

    let mut pending_dirs = vec![];
    let mut stack = vec![source.to_path_buf()];

    while let Some(dir) = stack.pop() {
        if is_cancelled(job) {
            return Err(JobError::Cancelled);
        }

        let mut entries = fs::read_dir(&dir).await?;

        while let Some(entry) = entries.next_entry().await? {
            let entry_path = entry.path();

            if entry.file_type().await?.is_dir() {
                stack.push(entry_path);
            } else {
                if is_cancelled(job) {
                    return Err(JobError::Cancelled);
                }

                let size = fs::metadata(&entry_path)
                    .await
                    .map(|metadata| metadata.len())
                    .unwrap_or_default();

                fs::remove_file(&entry_path).await?;
                job.done_bytes.fetch_add(size, Ordering::SeqCst);
                job.done_items.fetch_add(1, Ordering::SeqCst);
            }
        }

        pending_dirs.push(dir);
    }

    for dir in pending_dirs.iter().rev() {
        if is_cancelled(job) {
            return Err(JobError::Cancelled);
        }

        fs::remove_dir(dir).await?;
        job.done_items.fetch_add(1, Ordering::SeqCst);
    }

    Ok(())
}

/// Validate the request like the synchronous endpoints, measure the work,
/// register the job and spawn its task.
pub async fn start_transfer(
    root: &Path,
    channel_id: i32,
    user_id: i32,
    kind: TransferKind,
    source: &str,
    target: Option<&str>,
    recursive: bool,
) -> Result<TransferSnapshot, ServiceError> {
    let (source_path, _, _) = norm_abs_path(root, source)?;

    if !source_path.exists() {
        return Err(ServiceError::BadRequest("Source does not exist!".into()));
    }

    if is_protected_system_path(&source_path) {
        return Err(ServiceError::Forbidden("Access denied".to_string()));
    }

    let (target_path, total_bytes, total_items) = match kind {
        TransferKind::Copy | TransferKind::Move => {
            let target = target.ok_or_else(|| ServiceError::BadRequest("Missing target".into()))?;
            let (mut target_path, _, _) = norm_abs_path(root, target)?;

            if target_path.is_dir() {
                target_path = target_path.join(source_path.file_name().unwrap());
            }

            if source_path == target_path || target_path.exists() {
                return Err(ServiceError::BadRequest("Target already exists!".into()));
            }

            if source_path.is_dir() && target_path.starts_with(&source_path) {
                return Err(ServiceError::BadRequest(
                    "A folder cannot be moved into itself!".into(),
                ));
            }

            if !target_path.parent().is_some_and(Path::is_dir) {
                return Err(ServiceError::BadRequest(
                    "Target folder does not exist!".into(),
                ));
            }

            if is_protected_system_path(&target_path) {
                return Err(ServiceError::Forbidden("Access denied".to_string()));
            }

            let (total_bytes, total_items) = measure_tree(&source_path).await?;

            (Some(target_path), total_bytes, total_items)
        }
        TransferKind::Delete => {
            let (total_bytes, total_items) = measure_tree(&source_path).await?;

            (None, total_bytes, total_items)
        }
    };

    let job = Arc::new(TransferJob {
        id: Uuid::new_v4().to_string(),
        channel_id,
        user_id,
        kind,
        source: source_path.clone(),
        target: target_path.clone(),
        total_bytes,
        total_items,
        done_bytes: AtomicU64::new(0),
        done_items: AtomicU64::new(0),
        current_file: Mutex::new(String::new()),
        state: Mutex::new(TransferState::Running),
        message: Mutex::new(String::new()),
        recursive,
        cancel: Arc::new(AtomicBool::new(false)),
        started: Instant::now(),
    });

    register_job(Arc::clone(&job)).await;

    let task_job = Arc::clone(&job);

    match kind {
        TransferKind::Copy => {
            tokio::spawn(
                async move { run_copy(task_job, source_path, target_path.unwrap()).await },
            );
        }
        TransferKind::Move => {
            tokio::spawn(
                async move { run_move(task_job, source_path, target_path.unwrap()).await },
            );
        }
        TransferKind::Delete => {
            tokio::spawn(async move { run_delete(task_job, source_path).await });
        }
    }

    Ok(TransferSnapshot::from_job(&job))
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    async fn test_job(
        kind: TransferKind,
        source: PathBuf,
        target: Option<PathBuf>,
    ) -> Arc<TransferJob> {
        test_job_recursive(kind, source, target, true).await
    }

    async fn test_job_recursive(
        kind: TransferKind,
        source: PathBuf,
        target: Option<PathBuf>,
        recursive: bool,
    ) -> Arc<TransferJob> {
        Arc::new(TransferJob {
            id: Uuid::new_v4().to_string(),
            channel_id: 1,
            user_id: 1,
            kind,
            source,
            target,
            total_bytes: 0,
            total_items: 0,
            done_bytes: AtomicU64::new(0),
            done_items: AtomicU64::new(0),
            current_file: Mutex::new(String::new()),
            state: Mutex::new(TransferState::Running),
            message: Mutex::new(String::new()),
            recursive,
            cancel: Arc::new(AtomicBool::new(false)),
            started: Instant::now(),
        })
    }

    fn write_file(path: &Path, size: usize) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut file = std::fs::File::create(path).unwrap();
        file.write_all(&vec![0_u8; size]).unwrap();
    }

    #[tokio::test]
    async fn copy_tree_reports_progress_and_copies_content() {
        let base = std::env::temp_dir().join(format!(
            "ffplayout-transfer-copy-{}-{}",
            std::process::id(),
            Uuid::new_v4()
        ));
        write_file(&base.join("src/big.bin"), 3 * COPY_CHUNK_SIZE);
        write_file(&base.join("src/nested/small.bin"), 10);

        let job = test_job(TransferKind::Copy, base.join("src"), Some(base.join("dst"))).await;

        copy_tree(&job, &base.join("src"), &base.join("dst"))
            .await
            .unwrap();

        assert_eq!(
            fs::read(base.join("dst/big.bin")).await.unwrap().len(),
            3 * COPY_CHUNK_SIZE
        );
        assert_eq!(
            fs::read(base.join("dst/nested/small.bin"))
                .await
                .unwrap()
                .len(),
            10
        );
        assert_eq!(
            job.done_bytes.load(Ordering::SeqCst),
            3 * COPY_CHUNK_SIZE as u64 + 10
        );
        assert_eq!(job.done_items.load(Ordering::SeqCst), 2);

        fs::remove_dir_all(base).await.unwrap();
    }

    #[tokio::test]
    async fn cancelled_copy_stops_and_leaves_partial_target() {
        let base = std::env::temp_dir().join(format!(
            "ffplayout-transfer-cancel-{}-{}",
            std::process::id(),
            Uuid::new_v4()
        ));
        write_file(&base.join("src/big.bin"), 4 * COPY_CHUNK_SIZE);

        let job = test_job(TransferKind::Copy, base.join("src"), Some(base.join("dst"))).await;

        // Cancel from a side task while the chunk loop is running.
        let cancel_job = Arc::clone(&job);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(10)).await;
            cancel_job.cancel.store(true, Ordering::SeqCst);
        });

        let result = copy_tree(&job, &base.join("src"), &base.join("dst")).await;

        assert!(matches!(result, Err(JobError::Cancelled)));
        assert!(job.done_bytes.load(Ordering::SeqCst) < 4 * COPY_CHUNK_SIZE as u64);

        cleanup_partial_target(&base.join("dst")).await;
        assert!(!base.join("dst").exists());

        fs::remove_dir_all(base).await.unwrap();
    }

    #[tokio::test]
    async fn delete_tree_removes_everything_and_counts_progress() {
        let base = std::env::temp_dir().join(format!(
            "ffplayout-transfer-delete-{}-{}",
            std::process::id(),
            Uuid::new_v4()
        ));
        write_file(&base.join("src/one.bin"), 5);
        write_file(&base.join("src/two.bin"), 7);
        write_file(&base.join("src/nested/three.bin"), 11);

        let job = test_job(TransferKind::Delete, base.join("src"), None).await;

        delete_tree(&job, &base.join("src")).await.unwrap();

        assert!(!base.join("src").exists());
        assert_eq!(job.done_items.load(Ordering::SeqCst), 6);
        assert_eq!(job.done_bytes.load(Ordering::SeqCst), 23);

        fs::remove_dir_all(base).await.unwrap();
    }

    #[tokio::test]
    async fn non_recursive_delete_fails_on_a_full_folder() {
        let base = std::env::temp_dir().join(format!(
            "ffplayout-transfer-shallow-{}-{}",
            std::process::id(),
            Uuid::new_v4()
        ));
        write_file(&base.join("src/one.bin"), 5);

        let job = test_job_recursive(TransferKind::Delete, base.join("src"), None, false).await;

        let result = delete_tree(&job, &base.join("src")).await;

        assert!(matches!(result, Err(JobError::Failed(_))));
        assert!(base.join("src/one.bin").exists());

        fs::remove_dir_all(base).await.unwrap();
    }
}
