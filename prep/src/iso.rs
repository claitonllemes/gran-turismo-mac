//! Reading PS2 DVD ISO 9660 images, including the two layers of a
//! DVD9: the second layer has its own volume descriptor and its sectors
//! count from the start of that layer.

use std::fs::File;
use std::io::Write;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};

use crate::{Error, Result, invalid};

pub const SECTOR: u64 = 2048;

const DESCRIPTOR: &[u8] = b"\x01CD001";
const PVD_SECTOR: u64 = 16;
/// How far past the end of the first layer to look for the second one's descriptor.
const LAYER_SEARCH: u64 = 64;
const MAX_DEPTH: usize = 32;

#[derive(Debug, Clone)]
pub struct Layer {
    pub index: usize,
    /// Image sector where the layer starts.
    pub base: u64,
    pub volume: String,
    pub sectors: u64,
    root: (u32, u32),
}

impl Layer {
    fn parse(index: usize, base: u64, pvd: &[u8]) -> Layer {
        Layer {
            index,
            base,
            volume: String::from_utf8_lossy(&pvd[40..72]).trim().to_string(),
            sectors: u32_at(pvd, 80) as u64,
            root: (u32_at(pvd, 158), u32_at(pvd, 166)),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Path on the disc, separated by `/`, without the `;1` version.
    pub path: String,
    pub layer: usize,
    /// Absolute sector in the image.
    pub sector: u64,
    pub size: u64,
}

pub struct Image {
    file: File,
    layers: Vec<Layer>,
}

impl Image {
    pub fn open(path: impl AsRef<Path>) -> Result<Image> {
        let file = File::open(path)?;
        let sectors = file.metadata()?.len() / SECTOR;
        if sectors <= PVD_SECTOR {
            return Err(Error::NotIso);
        }
        let mut image = Image {
            file,
            layers: Vec::new(),
        };
        let pvd = image.read(PVD_SECTOR, 1)?;
        if !pvd.starts_with(DESCRIPTOR) {
            return Err(Error::NotIso);
        }
        let first = Layer::parse(0, 0, &pvd);
        let start = first.sectors.max(PVD_SECTOR + 1);
        let mut second = None;
        for sector in start..(start + LAYER_SEARCH).min(sectors) {
            let data = image.read(sector, 1)?;
            if data.starts_with(DESCRIPTOR) {
                second = Some(Layer::parse(1, sector - PVD_SECTOR, &data));
                break;
            }
        }
        image.layers.push(first);
        image.layers.extend(second);
        Ok(image)
    }

    pub fn layers(&self) -> &[Layer] {
        &self.layers
    }

    /// All files of both layers, in directory order.
    pub fn files(&self) -> Result<Vec<Entry>> {
        let mut out = Vec::new();
        for layer in &self.layers {
            self.walk(layer, layer.root.0, layer.root.1, "", 0, &mut out)?;
        }
        Ok(out)
    }

    /// Looks for a file case-insensitively; accepts `\` and `/` at the start.
    pub fn find(&self, path: &str) -> Result<Option<Entry>> {
        let wanted = path
            .replace('\\', "/")
            .trim_matches('/')
            .to_ascii_uppercase();
        Ok(self
            .files()?
            .into_iter()
            .find(|entry| entry.path.to_ascii_uppercase() == wanted))
    }

    pub fn read_file(&self, entry: &Entry) -> Result<Vec<u8>> {
        let mut data = vec![0; entry.size as usize];
        self.file.read_exact_at(&mut data, entry.sector * SECTOR)?;
        Ok(data)
    }

    /// Reads `data.len()` bytes of the file from `offset`.
    pub fn read_at(&self, entry: &Entry, offset: u64, data: &mut [u8]) -> Result<()> {
        if offset + data.len() as u64 > entry.size {
            return Err(invalid(crate::tr!(
                "{}: leitura além do fim do arquivo",
                "{}: read past the end of the file",
                entry.path
            )));
        }
        self.file
            .read_exact_at(data, entry.sector * SECTOR + offset)?;
        Ok(())
    }

    /// Copies the file to `root/<path on disc>` and returns the destination.
    pub fn extract(&self, entry: &Entry, root: &Path) -> Result<PathBuf> {
        let destination = root.join(&entry.path);
        if let Some(parent) = destination.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut out = File::create(&destination)?;
        let mut chunk = vec![0; 4 << 20];
        let mut offset = entry.sector * SECTOR;
        let mut left = entry.size;
        while left > 0 {
            let part = &mut chunk[..left.min(4 << 20) as usize];
            self.file.read_exact_at(part, offset)?;
            out.write_all(part)?;
            offset += part.len() as u64;
            left -= part.len() as u64;
        }
        Ok(destination)
    }

    fn read(&self, sector: u64, count: u64) -> Result<Vec<u8>> {
        let mut data = vec![0; (count * SECTOR) as usize];
        self.file.read_exact_at(&mut data, sector * SECTOR)?;
        Ok(data)
    }

    fn walk(
        &self,
        layer: &Layer,
        lba: u32,
        size: u32,
        prefix: &str,
        depth: usize,
        out: &mut Vec<Entry>,
    ) -> Result<()> {
        if depth > MAX_DEPTH {
            return Err(invalid(crate::tr!(
                "diretórios aninhados demais em {prefix}",
                "too many nested directories in {prefix}"
            )));
        }
        let size = size as usize;
        let data = self.read(
            layer.base + lba as u64,
            size.div_ceil(SECTOR as usize) as u64,
        )?;
        let mut offset = 0;
        while offset < size {
            let length = data[offset] as usize;
            if length == 0 {
                offset = (offset / SECTOR as usize + 1) * SECTOR as usize;
                continue;
            }
            let record = data
                .get(offset..offset + length)
                .filter(|record| record.len() >= 34 && 33 + record[32] as usize <= record.len())
                .ok_or_else(|| {
                    invalid(crate::tr!(
                        "registro de diretório inválido em {prefix} (setor {lba})",
                        "invalid directory record in {prefix} (sector {lba})"
                    ))
                })?;
            offset += length;
            let name = &record[33..33 + record[32] as usize];
            if name == b"\0" || name == b"\x01" {
                continue;
            }
            let name = String::from_utf8_lossy(name);
            let name = name.split(';').next().unwrap_or_default();
            if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\']) {
                return Err(invalid(crate::tr!(
                    "nome de arquivo inválido em {prefix}: {name:?}",
                    "invalid file name in {prefix}: {name:?}"
                )));
            }
            let path = format!("{prefix}{name}");
            let (extent, extent_size) = (u32_at(record, 2), u32_at(record, 10));
            if record[25] & 2 != 0 {
                self.walk(
                    layer,
                    extent,
                    extent_size,
                    &format!("{path}/"),
                    depth + 1,
                    out,
                )?;
            } else {
                out.push(Entry {
                    path,
                    layer: layer.index,
                    sector: layer.base + extent as u64,
                    size: extent_size as u64,
                });
            }
        }
        Ok(())
    }
}

fn u32_at(data: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(data[offset..offset + 4].try_into().unwrap())
}
