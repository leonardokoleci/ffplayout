use std::{
    io,
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool},
};

#[cfg(target_family = "unix")]
use std::os::unix::fs::MetadataExt;

use async_walkdir::{Filtering, WalkDir};
use axum::extract::Multipart;
use lexical_sort::{PathSort, natural_lexical_cmp};
use log::*;
use rand::seq::SliceRandom;
use tokio::{
    fs,
    sync::{Mutex, RwLock},
    task::JoinHandle,
};
use tokio_stream::StreamExt;

use crate::file::{
    MoveObject, PathObject, UploadAbortQuery, VideoFile, norm_abs_path,
    upload::{
        UploadStatus, UploadStatusQuery, abort_upload, finalize_upload, get_or_create_upload,
        received_ranges, sanitize_upload_filename, validate_batch_id, validate_chunk,
        validate_upload_metadata, write_upload_chunk,
    },
    watcher::watch,
};
use crate::player::utils::{Media, file_extension, include_file_extension};
use crate::utils::{config::PlayoutConfig, errors::ServiceError, paths::is_protected_system_path};

#[derive(Clone, Debug)]
pub struct LocalStorage {
    pub root: Arc<RwLock<PathBuf>>,
    pub extensions: Arc<RwLock<Vec<String>>>,
    pub watch_handler: Arc<Mutex<Option<JoinHandle<()>>>>,
}

impl LocalStorage {
    pub async fn new(root: PathBuf, extensions: Vec<String>) -> Result<Self, ServiceError> {
        if !root.is_dir() {
            fs::create_dir_all(&root).await.map_err(|error| {
                ServiceError::Conflict(format!(
                    "Cannot create storage folder {}: {error}",
                    root.display()
                ))
            })?;
        }

        Ok(Self {
            root: Arc::new(RwLock::new(root)),
            extensions: Arc::new(RwLock::new(extensions)),
            watch_handler: Arc::new(Mutex::new(None)),
        })
    }
}

/// Browsable filesystem roots: existing drive letters on Windows, the
/// filesystem root on Unix.
pub async fn drives() -> Vec<String> {
    #[cfg(windows)]
    {
        let mut roots = Vec::new();

        for letter in b'A'..=b'Z' {
            let root = format!("{}:\\", letter as char);

            if tokio::fs::metadata(&root).await.is_ok() {
                roots.push(root);
            }
        }

        roots
    }

    #[cfg(not(windows))]
    {
        vec!["/".to_string()]
    }
}

/// Upper bound for recursive search results, so a broad term on a large
/// tree cannot produce an endless response or stall the request.
const MAX_SEARCH_RESULTS: usize = 500;

impl LocalStorage {
    pub async fn browser(&self, path_obj: &PathObject) -> Result<PathObject, ServiceError> {
        let term = path_obj.search.trim();

        if !term.is_empty() {
            return self
                .search(term, &path_obj.source, path_obj.all_files)
                .await;
        }

        let (path, parent, path_component) =
            norm_abs_path(&self.root.read().await, &path_obj.source)?;
        let mut parent_folders = vec![];

        let parent_path = if path_component.is_empty() {
            self.root.read().await.clone()
        } else {
            path.parent().unwrap_or(&path).to_path_buf()
        };

        let mut obj = PathObject::new(path_component, Some(parent));
        obj.folders_only = path_obj.folders_only;

        if path != parent_path && !path_obj.folders_only {
            let mut parents = fs::read_dir(&parent_path).await?;

            while let Some(child) = parents.next_entry().await? {
                // Skip entries that cannot be stat'ed, e.g. locked Windows
                // system files, instead of failing the whole listing.
                let Ok(child_meta) = child.metadata().await else {
                    continue;
                };

                if !child_meta.is_dir() {
                    continue;
                }

                let child_path = child.path();

                if is_protected_system_path(&child_path) {
                    continue;
                }

                parent_folders.push(
                    child_path
                        .file_name()
                        .unwrap()
                        .to_string_lossy()
                        .to_string(),
                );
            }

            parent_folders.path_sort(natural_lexical_cmp);

            obj.parent_folders = Some(parent_folders);
        }

        let mut paths_obj = fs::read_dir(path).await?;

        let mut files = vec![];
        let mut folders = vec![];

        while let Some(child) = paths_obj.next_entry().await? {
            // Skip entries that cannot be stat'ed, e.g. locked Windows
            // system files, instead of failing the whole listing.
            let Ok(f_meta) = child.metadata().await else {
                continue;
            };

            // ignore hidden files/folders on unix
            if child.path().to_string_lossy().to_string().contains("/.") {
                continue;
            }

            if f_meta.is_dir() {
                let child_path = child.path();

                if is_protected_system_path(&child_path) {
                    continue;
                }

                folders.push(
                    child_path
                        .file_name()
                        .unwrap()
                        .to_string_lossy()
                        .to_string(),
                );
            } else if f_meta.is_file() && !path_obj.folders_only {
                let ext = file_extension(&child.path()).map(str::to_lowercase);

                if path_obj.all_files
                    || self
                        .extensions
                        .read()
                        .await
                        .contains(&ext.unwrap_or_default())
                {
                    files.push(child.path());
                }
            }
        }

        folders.path_sort(natural_lexical_cmp);
        files.path_sort(natural_lexical_cmp);
        let mut media_files = vec![];

        if path_obj.with_duration {
            // ffprobe is synchronous, so run the probes on the blocking
            // thread pool in small batches, otherwise large folders stall
            // the async executor for a long time.
            for chunk in files.chunks(16) {
                let mut tasks = Vec::with_capacity(chunk.len());

                for file in chunk {
                    let path = file.clone();

                    tasks.push(tokio::task::spawn_blocking(move || {
                        let name = path.file_name().unwrap().to_string_lossy().to_string();
                        let probe = ff_engine::probe_media(&path.to_string_lossy());

                        (name, probe)
                    }));
                }

                for task in tasks {
                    match task.await {
                        Ok((name, Ok(probe))) => {
                            let duration = probe.format.duration.unwrap_or_default();

                            media_files.push(VideoFile { name, duration });
                        }
                        Ok((_, Err(e))) => error!("{e:?}"),
                        Err(e) => error!("{e:?}"),
                    }
                }
            }
        } else {
            for file in files {
                media_files.push(VideoFile {
                    name: file.file_name().unwrap().to_string_lossy().to_string(),
                    duration: 0.0,
                });
            }
        }

        obj.folders = Some(folders);
        obj.files = Some(media_files);

        Ok(obj)
    }

    /// Recursive, case-insensitive name search below the source path.
    /// Results are browse sources: paths inside the storage root stay
    /// relative, absolute paths outside use forward slashes. Durations are
    /// not probed, so a broad search stays fast; the frontend fills them in
    /// when a result is dropped into a playlist.
    pub async fn search(
        &self,
        term: &str,
        source: &str,
        all_files: bool,
    ) -> Result<PathObject, ServiceError> {
        // Matching is case-insensitive and ignores surrounding whitespace,
        // regardless of who calls the search.
        let term = term.trim().to_lowercase();

        let root = self.root.read().await.clone();
        let (path, parent, path_component) = norm_abs_path(&root, source)?;

        let mut obj = PathObject::new(path_component, Some(parent));
        obj.with_duration = false;

        let mut folders = vec![];
        let mut files = vec![];
        let mut entries = WalkDir::new(&path).filter(|entry| async move {
            // Hidden and protected directories are neither results nor
            // traversed.
            if let Ok(file_type) = entry.file_type().await
                && file_type.is_dir()
                && (entry.file_name().to_string_lossy().starts_with('.')
                    || is_protected_system_path(&entry.path()))
            {
                return Filtering::IgnoreDir;
            }

            Filtering::Continue
        });

        while folders.len() + files.len() < MAX_SEARCH_RESULTS {
            let Some(entry) = entries.next().await else {
                break;
            };
            let Ok(entry) = entry else {
                continue;
            };

            // The search root itself is never a result.
            if entry.path() == path || entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }

            if !entry
                .file_name()
                .to_string_lossy()
                .to_lowercase()
                .contains(term.as_str())
            {
                continue;
            }

            let entry_path = entry.path().to_path_buf();

            // Absolute forward-slash sources keep search results usable
            // everywhere: they preview, browse and drop into playlists just
            // like extra-drive listings.
            let search_source = entry_path.to_string_lossy().replace('\\', "/");

            if entry
                .file_type()
                .await
                .is_ok_and(|file_type| file_type.is_dir())
            {
                folders.push(search_source);
            } else {
                let ext = file_extension(&entry_path).map(str::to_lowercase);

                if all_files
                    || self
                        .extensions
                        .read()
                        .await
                        .contains(&ext.unwrap_or_default())
                {
                    files.push(VideoFile {
                        name: search_source,
                        duration: 0.0,
                    });
                }
            }
        }

        folders.path_sort(natural_lexical_cmp);
        files.sort_by(|a, b| natural_lexical_cmp(&a.name, &b.name));

        obj.folders = Some(folders);
        obj.files = Some(files);

        Ok(obj)
    }

    pub async fn mkdir(&self, path_obj: &PathObject) -> Result<(), ServiceError> {
        let (path, _, _) = norm_abs_path(&self.root.read().await, &path_obj.source)?;

        if let Err(e) = fs::create_dir_all(&path).await {
            return Err(ServiceError::BadRequest(e.to_string()));
        }

        info!(
            "create folder: <span class=\"log-addr\">{}</span>",
            path.to_string_lossy()
        );

        Ok(())
    }

    pub async fn rename(&self, move_object: &MoveObject) -> Result<MoveObject, ServiceError> {
        let root = self.root.read().await.clone();
        let (source_path, _, _) = norm_abs_path(&root, &move_object.source)?;
        let (mut target_path, _, _) = norm_abs_path(&root, &move_object.target)?;

        if !source_path.exists() {
            return Err(ServiceError::BadRequest("Source does not exist!".into()));
        }

        if source_path == target_path {
            return Ok(MoveObject {
                source: move_object.source.clone(),
                target: move_object.target.clone(),
            });
        }

        if target_path.is_dir() {
            target_path = target_path.join(source_path.file_name().unwrap());
        }

        if target_path.exists() {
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

        rename_only(&source_path, &target_path).await
    }

    /// Copy a file or a whole folder to `target`. A target that points to an
    /// existing folder copies the source *into* that folder, like the rename
    /// endpoint. Copying a folder into itself or one of its children is
    /// rejected.
    pub async fn copy(&self, move_object: &MoveObject) -> Result<MoveObject, ServiceError> {
        let root = self.root.read().await.clone();
        let (source_path, _, _) = norm_abs_path(&root, &move_object.source)?;
        let (mut target_path, _, _) = norm_abs_path(&root, &move_object.target)?;

        if !source_path.exists() {
            return Err(ServiceError::BadRequest("Source does not exist!".into()));
        }

        if target_path.is_dir() {
            target_path = target_path.join(source_path.file_name().unwrap());
        }

        if source_path == target_path {
            return Err(ServiceError::BadRequest("Target already exists!".into()));
        }

        if target_path.exists() {
            return Err(ServiceError::BadRequest("Target already exists!".into()));
        }

        if source_path.is_dir() && target_path.starts_with(&source_path) {
            return Err(ServiceError::BadRequest(
                "A folder cannot be copied into itself!".into(),
            ));
        }

        if !target_path.parent().is_some_and(Path::is_dir) {
            return Err(ServiceError::BadRequest(
                "Target folder does not exist!".into(),
            ));
        }

        if source_path.is_file() {
            if let Err(e) = fs::copy(&source_path, &target_path).await {
                error!("{e}");

                return Err(ServiceError::BadRequest("Error in file copy!".into()));
            }
        } else if let Err(e) = copy_dir_all(&source_path, &target_path).await {
            error!("{e}");

            return Err(ServiceError::BadRequest("Error in folder copy!".into()));
        }

        info!(
            "copy: <span class=\"log-addr\">{}</span> to <span class=\"log-addr\">{}</span>",
            source_path.to_string_lossy(),
            target_path.to_string_lossy()
        );

        Ok(MoveObject {
            source: source_path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string(),
            target: target_path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string(),
        })
    }

    pub async fn remove(&self, source_path: &str, recursive: bool) -> Result<(), ServiceError> {
        let (source, _, _) = norm_abs_path(&self.root.read().await, source_path)?;

        if !source.exists() {
            return Err(ServiceError::BadRequest("Source does not exists!".into()));
        }

        if source.is_dir() {
            let res = if recursive {
                fs::remove_dir_all(source).await
            } else {
                fs::remove_dir(source).await
            };

            match res {
                Ok(..) => return Ok(()),
                Err(e) => {
                    error!("{e}");
                    return Err(ServiceError::BadRequest(
                        "Delete folder failed! (Folder must be empty)".into(),
                    ));
                }
            }
        }

        if source.is_file() {
            match fs::remove_file(source).await {
                Ok(_) => return Ok(()),
                Err(e) => {
                    error!("{e}");
                    return Err(ServiceError::BadRequest("Delete file failed!".into()));
                }
            };
        }

        Err(ServiceError::InternalServerError)
    }

    async fn upload_output_file(
        &self,
        path: &Path,
        file_name: &str,
    ) -> Result<PathBuf, ServiceError> {
        let (target_path, _, _) = norm_abs_path(&self.root.read().await, &path.to_string_lossy())?;
        let metadata = fs::metadata(&target_path).await.map_err(|error| {
            ServiceError::BadRequest(format!("Invalid upload directory: {error}"))
        })?;
        if !metadata.is_dir() {
            return Err(ServiceError::BadRequest(
                "Upload target is not a directory".to_string(),
            ));
        }

        Ok(target_path.join(file_name))
    }

    pub async fn upload_status(
        &self,
        query: &UploadStatusQuery,
        user_id: i32,
    ) -> Result<UploadStatus, ServiceError> {
        let file_name = sanitize_upload_filename(&query.file_name)?;
        validate_upload_metadata(query.size, &query.batch_id)?;
        let output_file = self.upload_output_file(&query.path, &file_name).await?;
        let upload =
            get_or_create_upload(query.size, &output_file, &query.batch_id, user_id).await?;

        Ok(UploadStatus {
            received_ranges: received_ranges(&upload).await,
        })
    }

    /// Abort a started upload and delete its partial data.
    pub async fn upload_abort(
        &self,
        query: &UploadAbortQuery,
        user_id: i32,
    ) -> Result<(), ServiceError> {
        let file_name = sanitize_upload_filename(&query.file_name)?;
        validate_batch_id(&query.batch_id)?;
        let output_file = self.upload_output_file(&query.path, &file_name).await?;

        abort_upload(&output_file, &query.batch_id, user_id).await
    }

    /// Store one upload chunk. Returns whether this was the final chunk,
    /// meaning the file is complete and listed in the browser.
    pub async fn upload(
        &self,
        mut data: Multipart,
        path: &Path,
        user_id: i32,
    ) -> Result<bool, ServiceError> {
        let mut file_name: Option<String> = None;
        let mut start: Option<u64> = None;
        let mut end: Option<u64> = None;
        let mut size: Option<u64> = None;
        let mut chunk_data: Option<Vec<u8>> = None;
        let mut batch_id: Option<String> = None;

        while let Some(field) = data.next_field().await? {
            match field.name().unwrap_or_default() {
                "fileName" => file_name = Some(field.text().await?),
                "start" => start = Some(field.text().await?.parse::<u64>()?),
                "end" => end = Some(field.text().await?.parse::<u64>()?),
                "size" => size = Some(field.text().await?.parse::<u64>()?),
                "chunk" => chunk_data = Some(field.bytes().await?.to_vec()),
                "batch_id" => batch_id = Some(field.text().await?),
                _ => {}
            }
        }

        let file_name = sanitize_upload_filename(
            &file_name.ok_or_else(|| ServiceError::BadRequest("Missing filename".into()))?,
        )?;
        let start = start.ok_or_else(|| ServiceError::BadRequest("Missing start offset".into()))?;
        let end = end.ok_or_else(|| ServiceError::BadRequest("Missing end offset".into()))?;
        let size = size.ok_or_else(|| ServiceError::BadRequest("Missing file size".into()))?;
        let chunk_data =
            chunk_data.ok_or_else(|| ServiceError::BadRequest("Missing chunk".into()))?;
        let batch_id =
            batch_id.ok_or_else(|| ServiceError::BadRequest("Missing batch id".into()))?;

        validate_upload_metadata(size, &batch_id)?;
        validate_chunk(start, end, size, chunk_data.len())?;

        let output_file = self.upload_output_file(path, &file_name).await?;
        let upload = get_or_create_upload(size, &output_file, &batch_id, user_id).await?;
        let finalized = write_upload_chunk(&upload, start, end, &chunk_data).await?;

        if finalized {
            finalize_upload(&output_file, &upload).await?;
            info!("Upload complete: {file_name}");
        }

        Ok(finalized)
    }

    pub async fn watchman(
        &self,
        config: PlayoutConfig,
        is_alive: Arc<AtomicBool>,
        sources: Arc<Mutex<Vec<Media>>>,
    ) {
        if let Some(old_handle) = self.watch_handler.lock().await.take() {
            old_handle.abort();
        }

        let channel_id = config.general.channel_id;
        let handle = tokio::spawn(async move {
            if let Err(error) = watch(config, is_alive, sources).await {
                error!(channel = channel_id; "File watcher stopped: {error}");
            }
        });

        *self.watch_handler.lock().await = Some(handle);
    }

    pub async fn stop_watch(&self) {
        if let Some(handle) = self.watch_handler.lock().await.take() {
            handle.abort();
        }
    }

    pub async fn fill_filler_list(
        &self,
        config: &PlayoutConfig,
        fillers: Option<Arc<Mutex<Vec<Media>>>>,
    ) -> Vec<Media> {
        let id = config.general.channel_id;
        let mut filler_list = vec![];
        let filler_path = &config.storage.filler_path;

        if filler_path.is_dir() {
            let config_clone = config.clone();
            let mut index = 0;
            let mut entries = WalkDir::new(&config_clone.storage.filler_path);

            while let Some(Ok(entry)) = entries.next().await {
                if entry.path().is_file() && include_file_extension(config, &entry.path()) {
                    let mut media = Media::new(index, &entry.path().to_string_lossy(), false).await;

                    if fillers.is_none()
                        && let Err(e) = media.add_probe(false).await
                    {
                        error!(channel = id; "{e:?}");
                    };

                    filler_list.push(media);
                    index += 1;
                }
            }

            if config.storage.shuffle {
                let mut rng = rand::rng();

                filler_list.shuffle(&mut rng);
            } else {
                filler_list.sort_by(|d1, d2| natural_lexical_cmp(&d1.source, &d2.source));
            }

            for (index, item) in filler_list.iter_mut().enumerate() {
                item.index = Some(index);
            }

            if let Some(f) = fillers.as_ref() {
                f.lock().await.clone_from(&filler_list);
            }
        } else if filler_path.is_file() {
            let mut media =
                Media::new(0, &config.storage.filler_path.to_string_lossy(), false).await;

            if fillers.is_none()
                && let Err(e) = media.add_probe(false).await
            {
                error!(channel = id; "{e:?}");
            };

            filler_list.push(media);

            if let Some(f) = fillers.as_ref() {
                f.lock().await.clone_from(&filler_list);
            }
        }

        filler_list
    }
}

async fn rename_only(source: &PathBuf, target: &PathBuf) -> Result<MoveObject, ServiceError> {
    match fs::rename(source, target).await {
        Ok(_) => Ok(MoveObject {
            source: source
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string(),
            target: target
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string(),
        }),
        Err(e) => {
            error!("{e}");
            if source.is_file() {
                copy_and_delete(source, target).await
            } else {
                Err(ServiceError::BadRequest("Renaming folder failed!".into()))
            }
        }
    }
}

async fn copy_and_delete(source: &PathBuf, target: &PathBuf) -> Result<MoveObject, ServiceError> {
    match fs::copy(&source, &target).await {
        Ok(_) => {
            if let Err(e) = fs::remove_file(source).await {
                error!("{e}");
                return Err(ServiceError::BadRequest(
                    "Removing File not possible!".into(),
                ));
            };

            Ok(MoveObject {
                source: source
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_string(),
                target: target
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_string(),
            })
        }
        Err(e) => {
            error!("{e}");
            Err(ServiceError::BadRequest("Error in file copy!".into()))
        }
    }
}

/// Recursively copy a folder tree. Empty directories and nested trees are
/// preserved; file copies happen on the blocking pool so large trees do not
/// stall the executor. Pending folders are tracked on an explicit stack, so
/// the walk does not need a boxed recursive future.
async fn copy_dir_all(source: &Path, target: &Path) -> io::Result<()> {
    fs::create_dir_all(target).await?;

    let mut stack = vec![(source.to_path_buf(), target.to_path_buf())];

    while let Some((source_dir, target_dir)) = stack.pop() {
        let mut entries = fs::read_dir(&source_dir).await?;

        while let Some(entry) = entries.next_entry().await? {
            let entry_path = entry.path();
            let entry_target = target_dir.join(entry.file_name());

            if entry.file_type().await?.is_dir() {
                fs::create_dir_all(&entry_target).await?;

                stack.push((entry_path, entry_target));
            } else {
                tokio::task::spawn_blocking(move || {
                    std::fs::copy(&entry_path, &entry_target).map(|_| ())
                })
                .await
                .map_err(|join_error| io::Error::other(join_error.to_string()))??;
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn search_finds_files_and_folders_below_the_source() {
        let base = std::env::temp_dir().join(format!(
            "ffplayout-storage-search-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        let storage = LocalStorage::new(base.clone(), vec!["mp4".to_string()])
            .await
            .unwrap();
        fs::create_dir_all(base.join("shows/season-01"))
            .await
            .unwrap();
        fs::write(base.join("shows/season-01/clip.mp4"), b"x")
            .await
            .unwrap();
        fs::write(base.join("shows/other.mp4"), b"x").await.unwrap();
        fs::write(base.join("shows/season-01/ignored.txt"), b"x")
            .await
            .unwrap();

        let result = storage.search("season", "shows", false).await.unwrap();

        assert_eq!(
            result.folders,
            Some(vec![
                base.join("shows/season-01")
                    .to_string_lossy()
                    .replace('\\', "/")
            ])
        );
        assert!(result.files.unwrap().is_empty());

        // The match is case-insensitive and results are absolute
        // forward-slash browse sources.
        let result = storage.search("CLIP", "", false).await.unwrap();

        assert_eq!(
            result.files.map(|files| files
                .iter()
                .map(|file| file.name.clone())
                .collect::<Vec<_>>()),
            Some(vec![
                base.join("shows/season-01/clip.mp4")
                    .to_string_lossy()
                    .replace('\\', "/")
            ])
        );

        // Files without a browsable extension are not results.
        let result = storage.search("ignored", "", false).await.unwrap();

        assert!(result.files.unwrap().is_empty());

        // With all_files the extension filter is bypassed.
        let result = storage.search("ignored", "", true).await.unwrap();

        assert_eq!(
            result.files.map(|files| files
                .iter()
                .map(|file| file.name.clone())
                .collect::<Vec<_>>()),
            Some(vec![
                base.join("shows/season-01/ignored.txt")
                    .to_string_lossy()
                    .replace('\\', "/")
            ])
        );

        // An empty result set keeps the shape of a folder listing.
        let result = storage
            .search("does-not-exist", "shows", false)
            .await
            .unwrap();

        assert!(result.folders.unwrap().is_empty());
        assert!(result.files.unwrap().is_empty());

        fs::remove_dir_all(base).await.unwrap();
    }

    #[tokio::test]
    async fn renames_directory_within_storage() {
        let base = std::env::temp_dir().join(format!(
            "ffplayout-storage-rename-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        let storage = LocalStorage::new(base.clone(), Vec::new()).await.unwrap();
        fs::create_dir(base.join("old-name")).await.unwrap();

        storage
            .rename(&MoveObject {
                source: "old-name".to_string(),
                target: "new-name".to_string(),
            })
            .await
            .unwrap();

        assert!(!base.join("old-name").exists());
        assert!(base.join("new-name").is_dir());
        fs::remove_dir_all(base).await.unwrap();
    }

    #[tokio::test]
    async fn copies_files_and_folder_trees() {
        let base = std::env::temp_dir().join(format!(
            "ffplayout-storage-copy-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        let storage = LocalStorage::new(base.clone(), Vec::new()).await.unwrap();
        fs::create_dir_all(base.join("shows/season-01"))
            .await
            .unwrap();
        fs::create_dir_all(base.join("backup")).await.unwrap();
        fs::write(base.join("shows/clip.mp4"), b"a").await.unwrap();
        fs::write(base.join("shows/season-01/inside.mp4"), b"b")
            .await
            .unwrap();

        storage
            .copy(&MoveObject {
                source: "shows/clip.mp4".to_string(),
                target: "backup/clip.mp4".to_string(),
            })
            .await
            .unwrap();

        assert_eq!(fs::read(base.join("backup/clip.mp4")).await.unwrap(), b"a");
        assert!(base.join("shows/clip.mp4").exists());

        // Copying into an existing folder places the source inside it.
        storage
            .copy(&MoveObject {
                source: "shows".to_string(),
                target: "backup".to_string(),
            })
            .await
            .unwrap();

        assert_eq!(
            fs::read(base.join("backup/shows/season-01/inside.mp4"))
                .await
                .unwrap(),
            b"b"
        );
        assert!(base.join("backup/shows/clip.mp4").exists());

        // An existing target file is rejected instead of overwritten.
        let conflict = storage
            .copy(&MoveObject {
                source: "shows/clip.mp4".to_string(),
                target: "backup/clip.mp4".to_string(),
            })
            .await;

        assert!(matches!(conflict, Err(ServiceError::BadRequest(_))));

        // A folder cannot be copied into one of its own children.
        let into_self = storage
            .copy(&MoveObject {
                source: "backup".to_string(),
                target: "backup/shows".to_string(),
            })
            .await;

        assert!(matches!(into_self, Err(ServiceError::BadRequest(_))));

        fs::remove_dir_all(base).await.unwrap();
    }

    #[tokio::test]
    async fn storage_creation_returns_error_instead_of_panicking() {
        let base = std::env::temp_dir().join(format!(
            "ffplayout-storage-error-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        fs::write(&base, b"not a directory").await.unwrap();

        let result = LocalStorage::new(base.join("child"), Vec::new()).await;

        assert!(matches!(result, Err(ServiceError::Conflict(_))));
        fs::remove_file(base).await.unwrap();
    }
}
