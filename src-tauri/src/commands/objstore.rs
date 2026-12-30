//! Object storage servers (RustFS, MinIO) beyond their versions: credentials, data.

#[allow(unused_imports)]
use super::*;
use crate::servers::objstore::{self, Credentials, Flavor};
use crate::servers::s3;

/// The flavor of an object storage runtime from the UI (anything else is refused).
fn flavor(runtime: Runtime) -> CmdResult<&'static Flavor> {
    match runtime {
        Runtime::RustFS | Runtime::MinIO => Ok(objstore::flavor(runtime)),
        _ => Err(super::servers::validation(format!("{} is not an object storage server", runtime.name()))),
    }
}

fn running(app: &AppHandle, runtime: Runtime) -> bool {
    super::servers::running(app, runtime).is_some()
}

#[tauri::command]
#[specta::specta]
pub async fn objstore_status(runtime: Runtime) -> CmdResult<objstore::ObjstoreStatus> {
    let f = flavor(runtime)?;
    blocking(move || Ok(objstore::status(f))).await
}

/// The root credentials (to show and copy on the Connection tab).
#[tauri::command]
#[specta::specta]
pub async fn objstore_credentials(runtime: Runtime) -> CmdResult<Credentials> {
    let f = flavor(runtime)?;
    blocking(move || Ok(objstore::credentials(f))).await
}

/// Change the root credentials (None: back to the defaults), restarting a running server.
#[tauri::command]
#[specta::specta]
pub async fn objstore_set_credentials(app: AppHandle, runtime: Runtime, credentials: Option<Credentials>) -> CmdResult<()> {
    let f = flavor(runtime)?;
    changing(app, &[Data::ServerConfig], move |app| {
        objstore::set_credentials(f, credentials.as_ref())?;
        if running(app, runtime) {
            super::servers::restart_same(app, runtime)?;
        }
        Ok(())
    })
    .await
}

/// Delete the data folder (every bucket). The server must be stopped; `typed` must be its id.
#[tauri::command]
#[specta::specta]
pub async fn objstore_remove_data(app: AppHandle, runtime: Runtime, typed: String) -> CmdResult<()> {
    let f = flavor(runtime)?;
    if typed != runtime.slug() {
        return Err(super::servers::validation(format!("Type {} to delete its data", runtime.slug())));
    }
    if running(&app, runtime) {
        return Err(super::servers::validation(format!("Stop {} before deleting its data", runtime.name())));
    }
    changing(app, &[Data::ServerData], move |_| objstore::remove_data(f)).await
}

// ------------------------------------------------------------------ Buckets tab (S3)

/// The S3 client of a running server (its Buckets tab needs it running).
fn s3(app: &AppHandle, runtime: Runtime) -> CmdResult<crate::servers::s3::Client> {
    let f = flavor(runtime)?;
    let on = super::servers::running(app, runtime).ok_or_else(|| super::servers::validation(format!("Start {} to see its buckets", runtime.name())))?;
    objstore::client(f, &on).map_err(anyhow_err)
}

/// A progress callback that logs `Uploaded 12.0 of 40.0 MB` about every 10%.
fn progress_log<'a>(ctx: &'a crate::tasks::TaskCtx, verb: &'a str) -> impl Fn(u64, u64) + 'a {
    let last = std::cell::Cell::new(0u64);
    move |done, total| {
        let step = (total / 10).max(1);
        if done == total || done >= last.get() + step {
            last.set(done);
            let mb = |b: u64| b as f64 / 1048576.0;
            (ctx.log)(format!("{verb} {:.1} of {:.1} MB", mb(done), mb(total)));
        }
    }
}

#[tauri::command]
#[specta::specta]
pub async fn objstore_buckets(app: AppHandle, runtime: Runtime) -> CmdResult<Vec<s3::Bucket>> {
    let c = s3(&app, runtime)?;
    blocking(move || c.buckets()).await
}

/// The folders and objects directly in `prefix` of `bucket` (at most 200).
#[tauri::command]
#[specta::specta]
pub async fn objstore_objects(app: AppHandle, runtime: Runtime, bucket: String, prefix: String) -> CmdResult<s3::ObjectList> {
    let c = s3(&app, runtime)?;
    blocking(move || c.objects(&bucket, &prefix)).await
}

#[tauri::command]
#[specta::specta]
pub async fn objstore_create_bucket(app: AppHandle, runtime: Runtime, bucket: String) -> CmdResult<()> {
    let c = s3(&app, runtime)?;
    changing(app, &[Data::ServerData], move |_| c.create_bucket(&bucket)).await
}

/// Delete a bucket and everything in it; `typed` must be its name. Returns the task id.
#[tauri::command]
#[specta::specta]
pub fn objstore_delete_bucket(app: AppHandle, state: State<AppState>, runtime: Runtime, bucket: String, typed: String) -> CmdResult<String> {
    if typed != bucket {
        return Err(super::servers::validation(format!("Type {bucket} to delete it")));
    }
    s3::check_bucket(&bucket).map_err(|e| super::servers::validation(e.to_string()))?;
    let c = s3(&app, runtime)?;
    Ok(state.tasks.spawn_cancellable(&app, &[Data::ServerData], move |ctx| c.delete_bucket(&bucket, &|line| (ctx.log)(line), &|| ctx.check().is_err())))
}

#[tauri::command]
#[specta::specta]
pub async fn objstore_delete_object(app: AppHandle, runtime: Runtime, bucket: String, key: String) -> CmdResult<()> {
    let c = s3(&app, runtime)?;
    changing(app, &[Data::ServerData], move |_| c.delete_object(&bucket, &key)).await
}

/// Upload a file (`path`, picked in an open dialog) into `prefix` of `bucket`, named as the file.
/// Returns the task id.
#[tauri::command]
#[specta::specta]
pub fn objstore_upload(app: AppHandle, state: State<AppState>, runtime: Runtime, bucket: String, prefix: String, path: String) -> CmdResult<String> {
    let file = std::path::PathBuf::from(&path);
    let name = file.file_name().and_then(|n| n.to_str()).map(str::to_string);
    let Some(name) = name.filter(|_| file.is_absolute() && file.is_file()) else {
        return Err(super::servers::validation(format!("Not a file: {path}")));
    };
    s3::check_prefix(&prefix).map_err(|e| super::servers::validation(e.to_string()))?;
    let key = format!("{prefix}{name}");
    s3::check_key(&key).map_err(|e| super::servers::validation(e.to_string()))?;
    let c = s3(&app, runtime)?;
    Ok(state.tasks.spawn_cancellable(&app, &[Data::ServerData], move |ctx| {
        c.upload(&bucket, &key, &file, &progress_log(ctx, "Uploaded"), &|| ctx.check().is_err())?;
        (ctx.log)(format!("Uploaded {path} as {bucket}/{key}."));
        Ok(())
    }))
}

/// Download `key` of `bucket` into `path` (picked in a save dialog). Returns the task id.
#[tauri::command]
#[specta::specta]
pub fn objstore_download(app: AppHandle, state: State<AppState>, runtime: Runtime, bucket: String, key: String, path: String) -> CmdResult<String> {
    let file = std::path::PathBuf::from(&path);
    if !file.is_absolute() || !file.parent().is_some_and(|p| p.is_dir()) || file.is_dir() {
        return Err(super::servers::validation(format!("Cannot save to {path}")));
    }
    let c = s3(&app, runtime)?;
    Ok(state.tasks.spawn_cancellable(&app, &[], move |ctx| {
        c.download(&bucket, &key, &file, &progress_log(ctx, "Downloaded"), &|| ctx.check().is_err())?;
        (ctx.log)(format!("Saved {bucket}/{key} to {path}."));
        Ok(())
    }))
}
