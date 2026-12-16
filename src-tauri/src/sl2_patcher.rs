use std::path::Path;

pub const STEAM_ID64_MIN: u64 = 0x0110_0001_0000_0000;
pub const STEAM_ID64_MAX: u64 = 0x0110_0001_FFFF_FFFF;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sl2PatchReport {
    pub old_steam_id: u64,
    pub new_steam_id: u64,
    pub patched_entries: usize,
    pub replaced_occurrences: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChecksumLayout {
    Leading,
    Trailing,
    None,
}

#[derive(Debug, Clone)]
struct Bnd4Entry {
    name: String,
    offset: usize,
    size: usize,
    layout: ChecksumLayout,
}

const MD5_S: [u32; 64] = [
    7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22,
    5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20,
    4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23,
    6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
];

const MD5_K: [u32; 64] = [
    0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee,
    0xf57c0faf, 0x4787c62a, 0xa8304613, 0xfd469501,
    0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be,
    0x6b901122, 0xfd987193, 0xa679438e, 0x49b40821,
    0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa,
    0xd62f105d, 0x02441453, 0xd8a1e681, 0xe7d3fbc8,
    0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed,
    0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a,
    0xfffa3942, 0x8771f681, 0x6d9d6122, 0xfde5380c,
    0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70,
    0x289b7ec6, 0xeaa127fa, 0xd4ef3085, 0x04881d05,
    0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665,
    0xf4292244, 0x432aff97, 0xab9423a7, 0xfc93a039,
    0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
    0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1,
    0xf7537e82, 0xbd3af235, 0x2ad7d2bb, 0xeb86d391,
];

/// Compute RFC 1321 MD5 digest without allocating/copying large buffers.
pub fn md5_digest(data: &[u8]) -> [u8; 16] {
    let mut a0: u32 = 0x6745_2301;
    let mut b0: u32 = 0xefcd_ab89;
    let mut c0: u32 = 0x98ba_dcfe;
    let mut d0: u32 = 0x1032_5476;

    #[inline(always)]
    fn process_block(
        chunk: &[u8; 64],
        a0: &mut u32,
        b0: &mut u32,
        c0: &mut u32,
        d0: &mut u32,
    ) {
        let mut m = [0u32; 16];
        for (i, word) in chunk.chunks_exact(4).enumerate() {
            m[i] = u32::from_le_bytes([word[0], word[1], word[2], word[3]]);
        }
        let mut a = *a0;
        let mut b = *b0;
        let mut c = *c0;
        let mut d = *d0;

        for i in 0..64 {
            let (f, g) = match i {
                0..=15 => ((b & c) | ((!b) & d), i),
                16..=31 => ((d & b) | ((!d) & c), (5 * i + 1) % 16),
                32..=47 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | (!d)), (7 * i) % 16),
            };
            let temp = d;
            d = c;
            c = b;
            let sum = a.wrapping_add(f).wrapping_add(MD5_K[i]).wrapping_add(m[g]);
            b = b.wrapping_add(sum.rotate_left(MD5_S[i]));
            a = temp;
        }

        *a0 = a0.wrapping_add(a);
        *b0 = b0.wrapping_add(b);
        *c0 = c0.wrapping_add(c);
        *d0 = d0.wrapping_add(d);
    }

    let mut chunks = data.chunks_exact(64);
    for chunk in &mut chunks {
        let block: &[u8; 64] = chunk.try_into().expect("exact 64-byte chunk");
        process_block(block, &mut a0, &mut b0, &mut c0, &mut d0);
    }

    let rem = chunks.remainder();
    let orig_bit_len = (data.len() as u64).wrapping_mul(8);
    let mut tail = [0u8; 128];
    tail[..rem.len()].copy_from_slice(rem);
    tail[rem.len()] = 0x80;
    let total_tail_len = if rem.len() < 56 { 64 } else { 128 };
    tail[total_tail_len - 8..total_tail_len].copy_from_slice(&orig_bit_len.to_le_bytes());

    let block0: &[u8; 64] = tail[..64].try_into().unwrap();
    process_block(block0, &mut a0, &mut b0, &mut c0, &mut d0);
    if total_tail_len == 128 {
        let block1: &[u8; 64] = tail[64..128].try_into().unwrap();
        process_block(block1, &mut a0, &mut b0, &mut c0, &mut d0);
    }

    let mut out = [0u8; 16];
    out[0..4].copy_from_slice(&a0.to_le_bytes());
    out[4..8].copy_from_slice(&b0.to_le_bytes());
    out[8..12].copy_from_slice(&c0.to_le_bytes());
    out[12..16].copy_from_slice(&d0.to_le_bytes());
    out
}

pub fn parse_steam_id64(raw: &str) -> Option<u64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let val = trimmed.parse::<u64>().ok()?;
    if (STEAM_ID64_MIN..=STEAM_ID64_MAX).contains(&val) {
        Some(val)
    } else {
        None
    }
}

pub fn resolve_target_steam_id64(target_dir: &Path) -> Option<u64> {
    if let Some(leaf) = target_dir.file_name().and_then(|s| s.to_str()) {
        if let Some(uid) = parse_steam_id64(leaf) {
            return Some(uid);
        }
    }
    let read = std::fs::read_dir(target_dir).ok()?;
    let mut found = None;
    for entry in read.filter_map(Result::ok) {
        if !entry.path().is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if let Some(uid) = parse_steam_id64(&name) {
            if found.is_some() {
                return None;
            }
            found = Some(uid);
        }
    }
    found
}

fn read_bnd4_name(data: &[u8], offset: usize, unicode: bool) -> String {
    if offset >= data.len() {
        return String::new();
    }
    if unicode {
        let mut units = Vec::new();
        let mut pos = offset;
        while pos + 1 < data.len() && units.len() < 128 {
            let code = u16::from_le_bytes([data[pos], data[pos + 1]]);
            if code == 0 {
                break;
            }
            units.push(code);
            pos += 2;
        }
        String::from_utf16_lossy(&units)
    } else {
        let end = data[offset..]
            .iter()
            .position(|&b| b == 0)
            .map(|rel| offset + rel)
            .unwrap_or(data.len())
            .min(offset + 256);
        String::from_utf8_lossy(&data[offset..end]).into_owned()
    }
}

fn parse_bnd4_entries(data: &[u8]) -> Option<Vec<Bnd4Entry>> {
    if data.len() < 0x40 || &data[0..4] != b"BND4" {
        return None;
    }
    let file_count = u32::from_le_bytes([data[0x0C], data[0x0D], data[0x0E], data[0x0F]]) as usize;
    if file_count == 0 || file_count > 64 {
        return None;
    }
    let header_size = u64::from_le_bytes(data[0x10..0x18].try_into().ok()?) as usize;
    let entry_header_size = u64::from_le_bytes(data[0x20..0x28].try_into().ok()?) as usize;
    if header_size < 0x40 || entry_header_size < 0x20 {
        return None;
    }
    let table_end = header_size.checked_add(file_count.checked_mul(entry_header_size)?)?;
    if table_end > data.len() {
        return None;
    }
    let unicode = data[0x30] != 0;

    let mut entries = Vec::with_capacity(file_count);
    for i in 0..file_count {
        let base = header_size + i * entry_header_size;
        let size = u64::from_le_bytes(data[base + 8..base + 16].try_into().ok()?) as usize;
        let offset = u32::from_le_bytes(data[base + 16..base + 20].try_into().ok()?) as usize;
        let name_offset = u32::from_le_bytes(data[base + 20..base + 24].try_into().ok()?) as usize;
        let end = offset.checked_add(size)?;
        if end > data.len() {
            return None;
        }
        let name = read_bnd4_name(data, name_offset, unicode);
        let layout = if size > 16 {
            let entry_slice = &data[offset..end];
            if entry_slice[..16] == md5_digest(&entry_slice[16..]) {
                ChecksumLayout::Leading
            } else if entry_slice[size - 16..] == md5_digest(&entry_slice[..size - 16]) {
                ChecksumLayout::Trailing
            } else {
                ChecksumLayout::None
            }
        } else {
            ChecksumLayout::None
        };
        entries.push(Bnd4Entry {
            name,
            offset,
            size,
            layout,
        });
    }

    if !entries.iter().any(|e| e.layout != ChecksumLayout::None) {
        return None;
    }
    Some(entries)
}

fn entry_payload_range(entry: &Bnd4Entry) -> Option<(usize, usize)> {
    match entry.layout {
        ChecksumLayout::Leading if entry.size > 16 => Some((entry.offset + 16, entry.offset + entry.size)),
        ChecksumLayout::Trailing if entry.size > 16 => Some((entry.offset, entry.offset + entry.size - 16)),
        _ => None,
    }
}

fn find_global_entry_index(entries: &[Bnd4Entry]) -> Option<usize> {
    if let Some(pos) = entries
        .iter()
        .position(|e| e.layout != ChecksumLayout::None && e.name.eq_ignore_ascii_case("USER_DATA10"))
    {
        return Some(pos);
    }
    if entries
        .get(10)
        .map(|e| e.layout != ChecksumLayout::None)
        .unwrap_or(false)
    {
        return Some(10);
    }
    entries.iter().rposition(|e| e.layout != ChecksumLayout::None)
}

fn scan_steam_id64_in_payload(payload: &[u8]) -> Option<u64> {
    let limit = payload.len().min(4096);
    let head = &payload[..limit];
    for step in [4usize, 1usize] {
        let mut pos = 0usize;
        while pos + 8 <= head.len() {
            let val = u64::from_le_bytes(head[pos..pos + 8].try_into().ok()?);
            if (STEAM_ID64_MIN..=STEAM_ID64_MAX).contains(&val) {
                return Some(val);
            }
            pos += step;
        }
    }
    None
}

fn discover_old_steam_id(
    data: &[u8],
    entries: &[Bnd4Entry],
    target_steam_id: u64,
    reference_local_sl2: Option<&[u8]>,
) -> Option<u64> {
    let global_idx = find_global_entry_index(entries)?;
    let (g_start, g_end) = entry_payload_range(&entries[global_idx])?;
    let global_payload = &data[g_start..g_end];

    if let Some(uid) = scan_steam_id64_in_payload(global_payload) {
        return if uid == target_steam_id {
            None
        } else {
            Some(uid)
        };
    }

    // Fallback 1: locate user's own SteamID64 offset in local reference USER_DATA10 (supports non-standard cracked IDs)
    if let Some(ref_bytes) = reference_local_sl2 {
        if let Some(ref_entries) = parse_bnd4_entries(ref_bytes) {
            if let Some(ref_global_idx) = find_global_entry_index(&ref_entries) {
                if let Some((r_start, r_end)) = entry_payload_range(&ref_entries[ref_global_idx]) {
                    let ref_payload = &ref_bytes[r_start..r_end];
                    let target_le = target_steam_id.to_le_bytes();
                    if let Some(rel_off) = ref_payload.windows(8).position(|w| w == target_le) {
                        if rel_off + 8 <= global_payload.len() {
                            let foreign_val = u64::from_le_bytes(
                                global_payload[rel_off..rel_off + 8].try_into().ok()?,
                            );
                            if foreign_val != 0 && foreign_val != target_steam_id {
                                return Some(foreign_val);
                            }
                        }
                    }
                }
            }
        }
    }

    // Fallback 2: scan other MD5-verified USER_DATA entries
    for entry in entries {
        if let Some((start, end)) = entry_payload_range(entry) {
            if let Some(uid) = scan_steam_id64_in_payload(&data[start..end]) {
                return if uid == target_steam_id {
                    None
                } else {
                    Some(uid)
                };
            }
        }
    }

    None
}

/// Automatically replace foreign SteamID64 occurrences in an unencrypted BND4 `.sl2` file
/// and recalculate the 16-byte MD5 checksums for every modified entry.
/// Returns `None` without mutating if the file is not an unencrypted MD5-verified BND4 `.sl2`,
/// or is already bound to `target_steam_id`.
pub fn patch_bnd4_sl2_steam_id(
    data: &mut [u8],
    target_steam_id: u64,
    reference_local_sl2: Option<&[u8]>,
) -> Option<Sl2PatchReport> {
    let entries = parse_bnd4_entries(data)?;
    let old_steam_id = discover_old_steam_id(data, &entries, target_steam_id, reference_local_sl2)?;
    if old_steam_id == target_steam_id {
        return None;
    }

    let old_le = old_steam_id.to_le_bytes();
    let new_le = target_steam_id.to_le_bytes();
    let mut patched_entries = 0usize;
    let mut replaced_occurrences = 0usize;

    for entry in &entries {
        let Some((p_start, p_end)) = entry_payload_range(entry) else {
            continue;
        };
        let mut entry_hits = 0usize;
        let payload = &mut data[p_start..p_end];
        let mut i = 0usize;
        while i + 8 <= payload.len() {
            if payload[i..i + 8] == old_le {
                payload[i..i + 8].copy_from_slice(&new_le);
                entry_hits += 1;
                i += 8;
            } else {
                i += 1;
            }
        }
        if entry_hits > 0 {
            let new_hash = md5_digest(&data[p_start..p_end]);
            match entry.layout {
                ChecksumLayout::Leading => {
                    data[entry.offset..entry.offset + 16].copy_from_slice(&new_hash);
                }
                ChecksumLayout::Trailing => {
                    let c_start = entry.offset + entry.size - 16;
                    data[c_start..entry.offset + entry.size].copy_from_slice(&new_hash);
                }
                ChecksumLayout::None => {}
            }
            patched_entries += 1;
            replaced_occurrences += entry_hits;
        }
    }

    if patched_entries == 0 {
        return None;
    }

    Some(Sl2PatchReport {
        old_steam_id,
        new_steam_id: target_steam_id,
        patched_entries,
        replaced_occurrences,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn build_synthetic_bnd4_sl2(steam_id: u64, leading_checksum: bool) -> Vec<u8> {
        let header_size = 0x40usize;
        let entry_header_size = 0x20usize;
        let file_count = 11usize;
        let name_block_start = header_size + file_count * entry_header_size;
        let mut name_bytes = Vec::new();
        let mut name_offsets = Vec::with_capacity(file_count);
        for i in 0..file_count {
            name_offsets.push(name_block_start + name_bytes.len());
            let name = format!("USER_DATA{i:02}\0");
            for code in name.encode_utf16() {
                name_bytes.extend_from_slice(&code.to_le_bytes());
            }
        }

        let mut data_offset = (name_block_start + name_bytes.len() + 15) & !15;
        let entry_payloads: Vec<Vec<u8>> = (0..file_count)
            .map(|i| {
                let mut payload = vec![0u8; 512];
                if i == 0 || i == 10 {
                    let steam_off = if i == 0 { 0x40 } else { 0x10 };
                    payload[steam_off..steam_off + 8].copy_from_slice(&steam_id.to_le_bytes());
                    payload[steam_off + 8..steam_off + 12].copy_from_slice(b"SAVE");
                }
                payload
            })
            .collect();

        let mut buf = vec![0u8; data_offset];
        buf[0..4].copy_from_slice(b"BND4");
        buf[0x0C..0x10].copy_from_slice(&(file_count as u32).to_le_bytes());
        buf[0x10..0x18].copy_from_slice(&(header_size as u64).to_le_bytes());
        buf[0x20..0x28].copy_from_slice(&(entry_header_size as u64).to_le_bytes());
        buf[0x30] = 1; // UTF-16 names
        buf[name_block_start..name_block_start + name_bytes.len()].copy_from_slice(&name_bytes);

        for (i, payload) in entry_payloads.iter().enumerate() {
            let entry_size = payload.len() + 16;
            let hbase = header_size + i * entry_header_size;
            buf[hbase + 8..hbase + 16].copy_from_slice(&(entry_size as u64).to_le_bytes());
            buf[hbase + 16..hbase + 20].copy_from_slice(&(data_offset as u32).to_le_bytes());
            buf[hbase + 20..hbase + 24]
                .copy_from_slice(&(name_offsets[i] as u32).to_le_bytes());

            let hash = md5_digest(payload);
            if leading_checksum {
                buf.extend_from_slice(&hash);
                buf.extend_from_slice(payload);
            } else {
                buf.extend_from_slice(payload);
                buf.extend_from_slice(&hash);
            }
            data_offset += entry_size;
        }
        buf
    }

    #[test]
    fn md5_matches_rfc1321_test_vectors() {
        let hex_of = |s: &[u8]| {
            md5_digest(s)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        };
        assert_eq!(hex_of(b""), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(hex_of(b"abc"), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(
            hex_of(b"message digest"),
            "f96b697d7cb7938d525a2f31aaf161d0"
        );
    }

    #[test]
    fn patches_synthetic_sekiro_and_elden_ring_bnd4_sl2_and_recalculates_md5() {
        let old_id = 76561198012345678u64;
        let new_id = 76561199521423560u64;

        for leading in [true, false] {
            let mut foreign = build_synthetic_bnd4_sl2(old_id, leading);
            let local_ref = build_synthetic_bnd4_sl2(new_id, leading);

            let report = patch_bnd4_sl2_steam_id(&mut foreign, new_id, Some(&local_ref)).unwrap();
            assert_eq!(report.old_steam_id, old_id);
            assert_eq!(report.new_steam_id, new_id);
            assert_eq!(report.patched_entries, 2);
            assert_eq!(report.replaced_occurrences, 2);

            // Re-parsing verifies every MD5 checksum is valid after patching
            let entries = parse_bnd4_entries(&foreign).unwrap();
            assert!(entries
                .iter()
                .all(|e| e.layout
                    == if leading {
                        ChecksumLayout::Leading
                    } else {
                        ChecksumLayout::Trailing
                    }));

            // Old ID is gone and calling again returns None (already bound)
            assert!(!foreign
                .windows(8)
                .any(|w| w == old_id.to_le_bytes()));
            assert!(patch_bnd4_sl2_steam_id(&mut foreign, new_id, Some(&local_ref)).is_none());
        }
    }

    #[test]
    fn skips_encrypted_or_non_bnd4_files_safely() {
        let new_id = 76561199521423560u64;
        let mut fake = b"NOT_A_BND4_FILE".to_vec();
        assert!(patch_bnd4_sl2_steam_id(&mut fake, new_id, None).is_none());

        // BND4 whose entries fail MD5 self-check (e.g. encrypted DS3 container) must not be touched
        let mut encrypted_like = build_synthetic_bnd4_sl2(76561198012345678u64, true);
        let original = encrypted_like.clone();
        // Corrupt MD5 headers on all entries to simulate AES-encrypted payloads
        for i in 0..11 {
            let hbase = 0x40 + i * 0x20;
            let off = u32::from_le_bytes(
                encrypted_like[hbase + 16..hbase + 20]
                    .try_into()
                    .unwrap(),
            ) as usize;
            encrypted_like[off] ^= 0xFF;
        }
        assert!(patch_bnd4_sl2_steam_id(&mut encrypted_like, new_id, None).is_none());
        assert_eq!(encrypted_like.len(), original.len());
    }
}
