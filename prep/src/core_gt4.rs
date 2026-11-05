//! `CORE.GT4`: o programa principal do Gran Turismo 4, compactado. O `BOOT2`
//! só descompacta este arquivo na memória e pula para ele, então o
//! recompilador precisa dele como um ELF comum.
//!
//! Formato: `u16` flags, `u32` tamanho descompactado e um fluxo deflate cru.
//! Descompactado: duas strings (`u16` tamanho + bytes), `i32` número de
//! seções, `u32` ponto de entrada e as seções (`u32` endereço, `u32` tamanho,
//! bytes). Todos os números em little-endian.

use crate::{Result, invalid};

/// `e_flags` dos ELF do EE (R5900).
pub const R5900_FLAGS: u32 = 0x2092_4001;

const ELF_HEADER: usize = 52;
const PROGRAM_HEADER: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    pub address: u32,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Core {
    pub entry: u32,
    /// Em ordem de endereço, sem sobreposição.
    pub segments: Vec<Segment>,
}

impl Core {
    pub fn parse(file: &[u8]) -> Result<Core> {
        let image = unpack(file)?;
        let (entry, sections) = sections(&image)?;
        Ok(Core {
            entry,
            segments: merge(sections)?,
        })
    }

    /// ELF32 MIPS little-endian com um `PT_LOAD` por segmento.
    pub fn elf(&self) -> Vec<u8> {
        let count = self.segments.len();
        let start = (ELF_HEADER + PROGRAM_HEADER * count).next_multiple_of(0x1000);
        let mut headers = Vec::with_capacity(PROGRAM_HEADER * count);
        let mut bodies = Vec::new();
        for segment in &self.segments {
            bodies.resize((start + bodies.len()).next_multiple_of(0x80) - start, 0);
            let size = segment.data.len() as u32;
            let offset = (start + bodies.len()) as u32;
            for value in [
                1,
                offset,
                segment.address,
                segment.address,
                size,
                size,
                7,
                0x80,
            ] {
                headers.extend_from_slice(&value.to_le_bytes());
            }
            bodies.extend_from_slice(&segment.data);
        }

        let mut out = Vec::with_capacity(start + bodies.len());
        out.extend_from_slice(b"\x7fELF\x01\x01\x01");
        out.resize(16, 0);
        out.extend_from_slice(&2u16.to_le_bytes()); // ET_EXEC
        out.extend_from_slice(&8u16.to_le_bytes()); // EM_MIPS
        out.extend_from_slice(&1u32.to_le_bytes());
        out.extend_from_slice(&self.entry.to_le_bytes());
        out.extend_from_slice(&(ELF_HEADER as u32).to_le_bytes()); // e_phoff
        out.extend_from_slice(&0u32.to_le_bytes()); // e_shoff
        out.extend_from_slice(&R5900_FLAGS.to_le_bytes());
        for value in [ELF_HEADER, PROGRAM_HEADER, count, 40, 0, 0] {
            out.extend_from_slice(&(value as u16).to_le_bytes());
        }
        out.extend_from_slice(&headers);
        out.resize(start, 0);
        out.extend_from_slice(&bodies);
        out
    }
}

fn unpack(file: &[u8]) -> Result<Vec<u8>> {
    if file.len() < 6 {
        return Err(invalid(crate::i18n::t(
            "CORE.GT4 curto demais",
            "CORE.GT4 is too short",
        )));
    }
    let flags = u16::from_le_bytes([file[0], file[1]]);
    let size = u32::from_le_bytes(file[2..6].try_into().unwrap()) as usize;
    let image =
        miniz_oxide::inflate::decompress_to_vec_with_limit(&file[6..], size).map_err(|error| {
            invalid(crate::tr!(
                "CORE.GT4 não é um fluxo deflate cru (flags 0x{flags:04x}): {error}",
                "CORE.GT4 is not a raw deflate stream (flags 0x{flags:04x}): {error}"
            ))
        })?;
    if image.len() != size {
        return Err(invalid(crate::tr!(
            "CORE.GT4 descompactou {} bytes, o cabeçalho diz {size}",
            "CORE.GT4 unpacked to {} bytes, the header says {size}",
            image.len()
        )));
    }
    Ok(image)
}

fn sections(image: &[u8]) -> Result<(u32, Vec<Segment>)> {
    let mut reader = Reader {
        data: image,
        offset: 0,
    };
    for _ in 0..2 {
        let length = reader.u16()? as usize;
        reader.bytes(length)?;
    }
    let count = reader.u32()? as i32;
    let entry = reader.u32()?;
    if count < 0 {
        return Err(invalid(crate::tr!(
            "CORE.GT4 com número de seções negativo: {count}",
            "CORE.GT4 has a negative section count: {count}"
        )));
    }
    let mut result = Vec::new();
    for _ in 0..count {
        let address = reader.u32()?;
        let size = reader.u32()? as usize;
        result.push(Segment {
            address,
            data: reader.bytes(size)?.to_vec(),
        });
    }
    if reader.offset != image.len() {
        return Err(invalid(crate::tr!(
            "a tabela de seções do CORE.GT4 termina em 0x{:x} de 0x{:x}",
            "the CORE.GT4 section table ends at 0x{:x} of 0x{:x}",
            reader.offset,
            image.len()
        )));
    }
    Ok((entry, result))
}

/// Junta seções que se sobrepõem, desde que os bytes em comum sejam iguais.
fn merge(mut parts: Vec<Segment>) -> Result<Vec<Segment>> {
    parts.sort_by_key(|part| (part.address, std::cmp::Reverse(part.data.len())));
    let mut segments: Vec<Segment> = Vec::new();
    for part in parts {
        if let Some(last) = segments.last_mut() {
            let end = last.address as u64 + last.data.len() as u64;
            if (part.address as u64) < end {
                let inside = (part.address - last.address) as usize;
                let overlap = &last.data[inside..(inside + part.data.len()).min(last.data.len())];
                if overlap != &part.data[..overlap.len()] {
                    return Err(invalid(crate::tr!(
                        "seções do CORE.GT4 se sobrepõem com bytes diferentes em 0x{:08x}",
                        "CORE.GT4 sections overlap with different bytes at 0x{:08x}",
                        part.address
                    )));
                }
                let extra = overlap.len();
                last.data.extend_from_slice(&part.data[extra..]);
                continue;
            }
        }
        segments.push(part);
    }
    if segments
        .iter()
        .any(|s| s.address as u64 + s.data.len() as u64 > 1 << 32)
    {
        return Err(invalid(crate::i18n::t(
            "seção do CORE.GT4 passa do fim do espaço de endereços",
            "a CORE.GT4 section runs past the end of the address space",
        )));
    }
    Ok(segments)
}

struct Reader<'a> {
    data: &'a [u8],
    offset: usize,
}

impl<'a> Reader<'a> {
    fn bytes(&mut self, count: usize) -> Result<&'a [u8]> {
        let slice = self
            .data
            .get(self.offset..self.offset.saturating_add(count))
            .ok_or_else(|| {
                invalid(crate::tr!(
                    "CORE.GT4 acaba no meio de uma seção (0x{:x})",
                    "CORE.GT4 ends in the middle of a section (0x{:x})",
                    self.offset
                ))
            })?;
        self.offset += count;
        Ok(slice)
    }

    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.bytes(2)?.try_into().unwrap()))
    }

    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.bytes(4)?.try_into().unwrap()))
    }
}
