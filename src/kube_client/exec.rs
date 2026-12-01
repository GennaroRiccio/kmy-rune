//! Reading files from inside a running container.
//!
//! Kubernetes only exposes a container's stdout/stderr. Anything the process
//! writes to its own filesystem is invisible to `kubectl logs`, so reaching it
//! means running a command through the exec API.

use k8s_openapi::api::core::v1::Pod;
use kube::Api;
use kube::api::AttachParams;
use tokio::io::AsyncRead;
use tokio::io::AsyncReadExt;
use tracing::instrument;

use super::KubeClient;
use crate::error::{Error, Result as KmyResult};

/// Hard cap on how much of a file is read.
///
/// A GUI cannot render a multi-gigabyte log file, and the whole content is
/// buffered in memory, so the read stops here and the output is marked as
/// truncated.
pub const MAX_FILE_BYTES: usize = 256 * 1024;

impl KubeClient {
    /// Read `path` from `container` by running `cat` through the exec API.
    ///
    /// This needs a shell inside the image: distroless containers fail with the
    /// runtime's error, which is returned as-is so the UI can show it.
    #[instrument(skip(self), fields(namespace = %namespace, pod = %pod, container = %container))]
    pub async fn read_container_file(
        &self,
        namespace: &str,
        pod: &str,
        container: &str,
        path: &str,
    ) -> KmyResult<String> {
        let api: Api<Pod> = Api::namespaced(self.client().clone(), namespace);
        let params = AttachParams::default().container(container);

        // `$1` keeps the path out of the shell source, so quotes or spaces in
        // it cannot be interpreted as syntax.
        let mut process = api
            .exec(pod, ["sh", "-c", "cat -- \"$1\"", "sh", path], &params)
            .await
            .map_err(Error::from)?;

        // Both streams must be drained concurrently: the transport blocks once
        // a channel's buffer fills, which would stall the other stream too.
        let stdout = process.stdout();
        let stderr = process.stderr();
        let (stdout, stderr) = tokio::join!(read_capped_opt(stdout), read_capped_opt(stderr));
        let stdout = stdout?;
        let stderr = stderr?;

        // `join` only reports transport failures; a non-zero exit (missing
        // file, no shell in the image) is visible through stderr only.
        process
            .join()
            .await
            .map_err(|error| Error::Internal(format!("exec failed: {error}")))?;

        if stdout.is_empty() {
            let message = String::from_utf8_lossy(&stderr).trim().to_string();
            if !message.is_empty() {
                return Err(Error::NotFound(message));
            }
        }

        let mut content = String::from_utf8_lossy(&stdout).into_owned();
        if stdout.len() >= MAX_FILE_BYTES {
            content.push_str("\n… output truncated at 256 KiB");
        }
        Ok(content)
    }
}

/// Read an optional stream up to [`MAX_FILE_BYTES`].
async fn read_capped_opt<R>(reader: Option<R>) -> KmyResult<Vec<u8>>
where
    R: AsyncRead + Unpin,
{
    match reader {
        Some(reader) => read_capped(reader).await,
        None => Ok(Vec::new()),
    }
}

/// Read at most [`MAX_FILE_BYTES`] from `reader`.
async fn read_capped<R>(mut reader: R) -> KmyResult<Vec<u8>>
where
    R: AsyncRead + Unpin,
{
    let mut output = Vec::new();
    (&mut reader)
        .take(MAX_FILE_BYTES as u64)
        .read_to_end(&mut output)
        .await
        .map_err(Error::from)?;
    Ok(output)
}
