//! Original bridge to BurstPeer's checked payload paths; no upstream filesystem
//! implementation is copied. Every operation revalidates the final opened file.
use anyhow::{Context, Result};
use burstpeer_contracts::AppError;
use burstpeer_storage::{PayloadFile, PayloadStore};
use librqbit::{
    ManagedTorrentShared, TorrentMetadata,
    storage::{BoxStorageFactory, StorageFactory, StorageFactoryExt, TorrentStorage},
};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

#[derive(Clone)]
pub(crate) struct CheckedStorageFactory(pub PathBuf, pub Arc<Mutex<Option<AppError>>>);

fn record<T>(result: Result<T>, fault: &Mutex<Option<AppError>>) -> Result<T> {
    let Some(error) = result.as_ref().err() else {
        return result;
    };
    if let Ok(mut current) = fault.lock() {
        *current = Some(crate::live::backend_error_ref(error));
    }
    result
}

impl StorageFactory for CheckedStorageFactory {
    type Storage = CheckedStorage;
    fn create(
        &self,
        _shared: &ManagedTorrentShared,
        metadata: &TorrentMetadata,
    ) -> Result<Self::Storage> {
        let result = (|| {
            // Validate the actual upstream index/path mapping, not a separately
            // reconstructed display name. PayloadStore applies Windows path policy.
            let files = metadata
                .file_infos
                .iter()
                .map(|file| {
                    let path = file
                        .relative_filename
                        .to_str()
                        .context("non-Unicode payload path")?;
                    Ok(PayloadFile {
                        relative_path: path.replace('\\', "/"),
                        length: file.len,
                    })
                })
                .collect::<Result<Vec<_>>>()?;
            let store = PayloadStore::open(&self.0, files)?;
            Ok(CheckedStorage {
                store: Mutex::new(Some(Arc::new(store))),
                fault: self.1.clone(),
            })
        })();
        record(result, &self.1)
    }
    fn clone_box(&self) -> BoxStorageFactory {
        self.clone().boxed()
    }
}

pub(crate) struct CheckedStorage {
    store: Mutex<Option<Arc<PayloadStore>>>,
    fault: Arc<Mutex<Option<AppError>>>,
}
impl CheckedStorage {
    fn store(&self) -> Result<Arc<PayloadStore>> {
        self.store
            .lock()
            .map_err(|_| anyhow::anyhow!("payload storage poisoned"))?
            .clone()
            .context("payload storage was taken")
    }
    fn index(index: usize) -> Result<u32> {
        u32::try_from(index).context("payload file index overflow")
    }
}
impl TorrentStorage for CheckedStorage {
    fn init(&mut self, _: &ManagedTorrentShared, _: &TorrentMetadata) -> Result<()> {
        record(
            (|| {
                self.store()?.prepare()?;
                Ok(())
            })(),
            &self.fault,
        )
    }
    fn pread_exact(&self, file_id: usize, offset: u64, buf: &mut [u8]) -> Result<()> {
        record(
            (|| {
                buf.copy_from_slice(&self.store()?.read_range(
                    Self::index(file_id)?,
                    offset,
                    buf.len(),
                )?);
                Ok(())
            })(),
            &self.fault,
        )
    }
    fn pwrite_all(&self, file_id: usize, offset: u64, buf: &[u8]) -> Result<()> {
        record(
            (|| {
                self.store()?
                    .write_range(Self::index(file_id)?, offset, buf)?;
                Ok(())
            })(),
            &self.fault,
        )
    }
    fn ensure_file_length(&self, file_id: usize, length: u64) -> Result<()> {
        let store = self.store()?;
        anyhow::ensure!(
            store
                .files()
                .get(file_id)
                .context("unknown payload file")?
                .length
                == length,
            "unexpected payload length"
        );
        // prepare() creates missing files and rejects mismatched existing files;
        // upstream cannot silently truncate unrelated content.
        Ok(())
    }
    fn remove_file(&self, _: usize, _: &Path) -> Result<()> {
        anyhow::bail!("payload deletion is unsupported")
    }
    fn remove_directory_if_empty(&self, _: &Path) -> Result<()> {
        anyhow::bail!("payload deletion is unsupported")
    }
    fn take(&self) -> Result<Box<dyn TorrentStorage>> {
        let store = self
            .store
            .lock()
            .map_err(|_| anyhow::anyhow!("payload storage poisoned"))?
            .take()
            .context("payload storage already taken")?;
        Ok(Box::new(Self {
            store: Mutex::new(Some(store)),
            fault: self.fault.clone(),
        }))
    }
}
