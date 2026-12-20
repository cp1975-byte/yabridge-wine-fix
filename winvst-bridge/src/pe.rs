//! A small reader for Windows `.dll`/`.vst3`/`.clap` files: tells 32-bit from 64-bit and lists the
//! exported function names, which is how plugins are told apart from ordinary libraries.

use std::fs;
use std::path::Path;

pub struct PeInfo {
    pub is_64_bit: bool,
    pub exports: Vec<String>,
}

fn u16_at(b: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(o..o + 2)?.try_into().ok()?))
}
fn u32_at(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?))
}

pub fn parse(path: &Path) -> Result<PeInfo, String> {
    let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    parse_bytes(&bytes).ok_or_else(|| format!("'{}' is not a valid Windows file", path.display()))
}

pub fn parse_bytes(b: &[u8]) -> Option<PeInfo> {
    if b.get(0..2)? != b"MZ" {
        return None;
    }
    let pe = u32_at(b, 0x3C)? as usize;
    if b.get(pe..pe + 4)? != b"PE\0\0" {
        return None;
    }
    let coff = pe + 4;
    let num_sections = u16_at(b, coff + 2)? as usize;
    let opt_size = u16_at(b, coff + 16)? as usize;
    let opt = coff + 20;
    let magic = u16_at(b, opt)?;
    let is_64_bit = match magic {
        0x20B => true,
        0x10B => false,
        _ => return None,
    };
    let data_dir = opt + if is_64_bit { 112 } else { 96 };
    let num_dirs = u32_at(b, opt + if is_64_bit { 108 } else { 92 })?;
    let sections = opt + opt_size;

    let rva_to_off = |rva: u32| -> Option<usize> {
        for i in 0..num_sections {
            let s = sections + i * 40;
            let vsize = u32_at(b, s + 8)?;
            let vaddr = u32_at(b, s + 12)?;
            let raw_size = u32_at(b, s + 16)?;
            let raw_ptr = u32_at(b, s + 20)?;
            let size = vsize.max(raw_size);
            if rva >= vaddr && rva < vaddr.saturating_add(size) {
                return Some((rva - vaddr + raw_ptr) as usize);
            }
        }
        None
    };

    let mut exports = Vec::new();
    if num_dirs > 0 {
        let export_rva = u32_at(b, data_dir)?;
        if export_rva != 0 {
            if let Some(ed) = rva_to_off(export_rva) {
                let count = u32_at(b, ed + 24).unwrap_or(0).min(100_000) as usize;
                let names_rva = u32_at(b, ed + 32).unwrap_or(0);
                if let Some(names) = rva_to_off(names_rva) {
                    for i in 0..count {
                        let Some(name_rva) = u32_at(b, names + i * 4) else { break };
                        let Some(off) = rva_to_off(name_rva) else { continue };
                        let end = b[off..].iter().take(512).position(|&c| c == 0).map(|p| off + p);
                        if let Some(end) = end {
                            exports.push(String::from_utf8_lossy(&b[off..end]).into_owned());
                        }
                    }
                }
            }
        }
    }
    Some(PeInfo { is_64_bit, exports })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Build a tiny 64-bit PE image with one section holding an export table.
    pub(crate) fn fake_pe(names: &[&str]) -> Vec<u8> {
        let mut b = vec![0u8; 0x400];
        b[0..2].copy_from_slice(b"MZ");
        b[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        b[0x80..0x84].copy_from_slice(b"PE\0\0");
        let coff = 0x84;
        b[coff + 2..coff + 4].copy_from_slice(&1u16.to_le_bytes());
        b[coff + 16..coff + 18].copy_from_slice(&240u16.to_le_bytes());
        let opt = coff + 20;
        b[opt..opt + 2].copy_from_slice(&0x20Bu16.to_le_bytes());
        b[opt + 108..opt + 112].copy_from_slice(&16u32.to_le_bytes());
        b[opt + 112..opt + 116].copy_from_slice(&0x1000u32.to_le_bytes());
        let sec = opt + 240;
        b[sec + 8..sec + 12].copy_from_slice(&0x200u32.to_le_bytes());
        b[sec + 12..sec + 16].copy_from_slice(&0x1000u32.to_le_bytes());
        b[sec + 16..sec + 20].copy_from_slice(&0x200u32.to_le_bytes());
        b[sec + 20..sec + 24].copy_from_slice(&0x200u32.to_le_bytes());
        let ed = 0x200;
        b[ed + 24..ed + 28].copy_from_slice(&(names.len() as u32).to_le_bytes());
        b[ed + 32..ed + 36].copy_from_slice(&0x1040u32.to_le_bytes());
        let mut str_off = 0x280;
        for (i, n) in names.iter().enumerate() {
            let rva = 0x1000 + (str_off - 0x200) as u32;
            b[0x240 + i * 4..0x244 + i * 4].copy_from_slice(&rva.to_le_bytes());
            b[str_off..str_off + n.len()].copy_from_slice(n.as_bytes());
            str_off += n.len() + 1;
        }
        b
    }

    #[test]
    fn reads_exports() {
        let info = parse_bytes(&fake_pe(&["GetPluginFactory", "InitDll"])).unwrap();
        assert!(info.is_64_bit);
        assert_eq!(info.exports, vec!["GetPluginFactory", "InitDll"]);
    }
}
