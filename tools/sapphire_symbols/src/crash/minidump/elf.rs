//! A gap between ELF segments can make the Linux dump writer list the executable mapping
//! as a separate module. Breakpad offsets still count from the first PT_LOAD of that image.

use std::collections::BTreeMap;

use goblin::elf::program_header::{PF_X, PT_LOAD, ProgramHeader};
use minidump::{MinidumpLinuxMaps, MinidumpModuleList, Module};

use crate::store::Packaged;

/// Keyed by the dump's module base. Absent means unchanged. None means that a split
/// mapping cannot be tied to its header, so looking up any offset in it would be a guess.
pub(super) fn split_bases(
    modules: &MinidumpModuleList,
    maps: &MinidumpLinuxMaps<'_>,
    packages: &[Packaged],
) -> BTreeMap<u64, Option<u64>> {
    let mut bases = BTreeMap::new();
    for module in modules.iter() {
        let start = module.base_address();
        let Some(mapping) = maps.memory_info_at_address(start) else {
            // A repeated ELF identity alone cannot distinguish a second load from a split.
            if matches!(module.codeview_info, Some(minidump::CodeView::Elf(_)))
                && let Some(id) = module.code_identifier()
                && modules.iter().any(|other| {
                    other.base_address() != start && other.code_identifier().as_ref() == Some(&id)
                })
            {
                bases.insert(start, None);
            }
            continue;
        };
        if !mapping.is_executable() || mapping.map.offset == 0 {
            continue;
        }
        let base = (|| {
            let id = module.code_identifier()?;
            let debug = module.debug_identifier()?.breakpad().to_string();
            let package = packages.iter().find(|package| {
                package.module.format == crate::Format::Elf
                    && package.is(&debug)
                    && package.module.code_id.eq_ignore_ascii_case(id.as_str())
            })?;
            // A warm .sym cache alone cannot tell us the executable segment's virtual address.
            let bytes = std::fs::read(&package.symbols).ok()?;
            let elf = goblin::elf::Elf::parse(&bytes).ok()?;
            if !crate::hex(&crate::build_id(&elf, &bytes).ok()?).eq_ignore_ascii_case(id.as_str()) {
                return None;
            }
            let base = image_base(maps, start, &elf.program_headers)?;
            let first = modules.module_at_address(base)?;
            (first.base_address() == base && first.code_identifier()? == id).then_some(base)
        })();
        bases.insert(start, base);
    }
    bases
}

/// Match a file byte in the executable mapping to that byte in a PT_LOAD. The lowest
/// virtual address is subtracted by the .sym writer too, including for non-PIE links.
fn image_base(maps: &MinidumpLinuxMaps<'_>, start: u64, headers: &[ProgramHeader]) -> Option<u64> {
    let text = &maps.memory_info_at_address(start)?.map;
    let loads = headers.iter().filter(|ph| ph.p_type == PT_LOAD);
    let first = loads.clone().min_by_key(|ph| ph.p_vaddr)?;
    if first.p_offset != 0 || text.inode == 0 || text.address.0 != start {
        return None;
    }
    let mut candidates = loads.filter(|ph| ph.p_flags & PF_X != 0).filter_map(|ph| {
        let addr = start.checked_add(ph.p_offset.checked_sub(text.offset)?)?;
        if addr >= text.address.1 {
            return None;
        }
        let base = addr.checked_sub(ph.p_vaddr.checked_sub(first.p_vaddr)?)?;
        if base >= start {
            return None;
        }
        let header = &maps.memory_info_at_address(base)?.map;
        (header.address.0 == base
            && header.offset == 0
            && header.dev == text.dev
            && header.inode == text.inode
            && header.pathname == text.pathname)
            .then_some(base)
    });
    let base = candidates.next()?;
    candidates.next().is_none().then_some(base)
}

#[cfg(test)]
mod tests {
    use super::*;
    use minidump::MinidumpStream as _;

    #[test]
    fn split_segments_match_one_loaded_instance_even_with_a_nonzero_first_address() {
        let maps = |bytes| MinidumpLinuxMaps::read(bytes, &[], minidump::Endian::Little, None).unwrap();
        let loaded = maps(
            b"10000-12000 r--p 00000000 08:01 1 /game\n\
                            15000-16000 r-xp 00001000 08:01 1 /game\n\
                            20000-22000 r--p 00000000 08:01 1 /game\n\
                            25000-26000 r-xp 00001000 08:01 1 /game\n\
                            30000-32000 r--p 00000000 08:01 2 /game\n\
                            35000-36000 r-xp 00001000 08:01 1 /game\n\
                            45000-46000 r-xp 00001000 08:01 1 /game\n",
        );
        let mut headers = [
            ProgramHeader { p_type: PT_LOAD, p_vaddr: 0x400000, ..Default::default() },
            ProgramHeader {
                p_type: PT_LOAD,
                p_vaddr: 0x405800,
                p_offset: 0x1800,
                p_flags: PF_X,
                ..Default::default()
            },
        ];
        assert_eq!(image_base(&loaded, 0x15000, &headers), Some(0x10000));
        assert_eq!(image_base(&loaded, 0x25000, &headers), Some(0x20000));
        assert_eq!(image_base(&loaded, 0x35000, &headers), None, "different inode");
        assert_eq!(image_base(&loaded, 0x45000, &headers), None, "missing header");
        headers[1].p_vaddr = 0x402800;
        let contiguous =
            maps(b"10000-12000 r--p 00000000 08:01 1 /game\n12000-13000 r-xp 00001000 08:01 1 /game\n");
        assert_eq!(image_base(&contiguous, 0x12000, &headers), Some(0x10000));
    }
}
