//! A desktop minidump, walked by `minidump-processor` with the store's `.sym` files.

mod elf;

use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::Context as _;
use breakpad_symbols::SimpleModule;
use minidump::{Minidump, MinidumpModuleList, Module};
use minidump_unwind::{
    CallStack, FileError, FileKind, FillSymbolError, FrameSymbolizer, FrameWalker, SymbolProvider, Symbolizer,
};

use super::{Crash, Frame, Location, Reader, Thread, block_on, leaf};
use crate::store::Packaged;

pub(super) fn read(bytes: Vec<u8>, reader: &Reader<'_>) -> anyhow::Result<Crash> {
    let dump = Minidump::read(bytes).context("not a minidump")?;
    // Every module of ours gets its `.sym` before the walk, which looks them up in the store.
    let modules: MinidumpModuleList = dump.get_stream().context("the minidump lists no modules")?;
    for module in modules.iter() {
        if let Some(id) = module.debug_identifier() {
            reader.module(&module.code_file(), &id.breakpad().to_string())?;
        }
    }
    let maps = dump.get_stream::<minidump::MinidumpLinuxMaps<'_>>().unwrap_or_default();
    let bases = elf::split_bases(&modules, &maps, reader.packaged);
    let provider = Named { symbolizer: &reader.symbolizer, packaged: reader.packaged, bases };
    let state = block_on(minidump_processor::process_minidump(&dump, &provider))
        .context("minidump-processor can't read it")?;

    let mut summary = Vec::new();
    if let Some(exception) = &state.exception_info {
        summary.push(format!("{} at {:#x}", exception.reason, exception.address.0));
    }
    if let Some(assertion) = &state.assertion {
        summary.push(assertion.clone());
    }
    let threads = selected(&state.threads, state.requesting_thread, &mut summary)
        .map(|stack| {
            for frame in &stack.frames {
                if let Some(module) = &frame.module && provider.base(module).is_none() {
                    summary.push(format!(
                        "{} at {:#x}: no verified ELF image base. Need the header mapping and matching native symbols",
                        leaf(&module.code_file()), frame.instruction
                    ));
                }
            }
            thread(stack, &provider, reader)
        })
        .into_iter()
        .collect();
    Ok(Crash { kind: "minidump", summary, threads })
}

fn selected<'a>(
    threads: &'a [CallStack],
    index: Option<usize>,
    summary: &mut Vec<String>,
) -> Option<&'a CallStack> {
    let stack = index.and_then(|i| threads.get(i));
    let reason = match stack {
        Some(stack) if stack.frames.is_empty() => {
            format!("requesting thread has no frames ({:?})", stack.info)
        }
        Some(_) => "showing the requesting thread".to_owned(),
        None => "no requesting thread identified, so no stack selected".to_owned(),
    };
    summary.push(format!("{} threads, {reason}", threads.len()));
    stack
}

fn thread(stack: &CallStack, provider: &Named<'_>, reader: &Reader<'_>) -> Thread {
    Thread {
        name: match &stack.thread_name {
            Some(name) => format!("{} {name}", stack.thread_id),
            None => stack.thread_id.to_string(),
        },
        crashed: true,
        frames: stack
            .frames
            .iter()
            .map(|frame| Frame {
                address: frame.instruction,
                module: frame.module.as_ref().and_then(|module| {
                    let named = provider.renamed(module).and_then(|renamed| renamed.debug_file);
                    let code_file = module.code_file();
                    if let Some(id) = module.debug_identifier()
                        && let Some(mismatch) = reader
                            .other_builds
                            .borrow_mut()
                            .get_mut(&(leaf(&code_file).to_owned(), id.breakpad().to_string()))
                    {
                        mismatch.frames += 1;
                        if frame.function_name.is_some()
                            || frame.source_file_name.is_some()
                            || !frame.inlines.is_empty()
                        {
                            mismatch.resolved += 1;
                        }
                    }
                    let name = named.unwrap_or_else(|| leaf(&code_file).to_owned());
                    Some((name, frame.instruction.checked_sub(provider.base(module)?)?))
                }),
                // `minidump-unwind` lists them innermost first already, as `Frame` does.
                inlined: frame
                    .inlines
                    .iter()
                    .map(|inline| Location {
                        function: Some(inline.function_name.clone()),
                        file: inline.source_file_name.clone(),
                        line: inline.source_line,
                    })
                    .collect(),
                location: Location {
                    function: frame.function_name.clone(),
                    file: frame.source_file_name.clone(),
                    line: frame.source_line,
                },
                found_by: Some(frame.trust.as_str()),
            })
            .collect(),
    }
}

/// The store's symbols, looked up by each module's debug file and ID as the minidump names them, except that a
/// module of ours is named by the debug file its package records: the macOS monitor writes the
/// executable's as `<Unknown>`, since it can't read the main image's path, and its ID alone finds it.
struct Named<'a> {
    symbolizer: &'a Symbolizer,
    packaged: &'a [Packaged],
    bases: BTreeMap<u64, Option<u64>>,
}

impl Named<'_> {
    fn base(&self, module: &(dyn Module + Sync)) -> Option<u64> {
        let start = module.base_address();
        self.bases.get(&start).copied().unwrap_or(Some(start))
    }

    /// Use the package's debug file and the image base the .sym writer used.
    fn renamed(&self, module: &(dyn Module + Sync)) -> Option<SimpleModule> {
        let id = module.debug_identifier()?;
        let packaged = self.packaged.iter().find(|packaged| packaged.is(&id.breakpad().to_string()))?;
        let debug_file = &packaged.module.debug_file;
        let base = self.base(module)?;
        if base == module.base_address() && module.debug_file().is_some_and(|name| leaf(&name) == debug_file)
        {
            return None;
        }
        Some(SimpleModule {
            base_address: Some(base),
            size: Some(module.size().saturating_add(module.base_address() - base)),
            code_file: Some(module.code_file().into_owned()),
            code_identifier: module.code_identifier(),
            debug_file: Some(debug_file.clone()),
            debug_id: Some(id),
            version: None,
        })
    }
}

#[async_trait::async_trait]
impl SymbolProvider for Named<'_> {
    async fn fill_symbol(
        &self,
        module: &(dyn Module + Sync),
        frame: &mut (dyn FrameSymbolizer + Send),
    ) -> Result<(), FillSymbolError> {
        self.base(module).ok_or(FillSymbolError {})?;
        match self.renamed(module) {
            Some(renamed) => self.symbolizer.fill_symbol(&renamed, frame).await,
            None => self.symbolizer.fill_symbol(module, frame).await,
        }
    }

    async fn walk_frame(
        &self,
        module: &(dyn Module + Sync),
        walker: &mut (dyn FrameWalker + Send),
    ) -> Option<()> {
        self.base(module)?;
        match self.renamed(module) {
            Some(renamed) => self.symbolizer.walk_frame(&renamed, walker).await,
            None => self.symbolizer.walk_frame(module, walker).await,
        }
    }

    async fn get_file_path(
        &self,
        module: &(dyn Module + Sync),
        kind: FileKind,
    ) -> Result<PathBuf, FileError> {
        self.base(module).ok_or(FileError::NotFound)?;
        match self.renamed(module) {
            Some(renamed) => self.symbolizer.get_file_path(&renamed, kind).await,
            None => self.symbolizer.get_file_path(module, kind).await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_requesting_stack_is_selected() {
        let threads =
            [17, 18].map(|id| CallStack::with_info(id, minidump_unwind::CallStackInfo::MissingContext));
        let mut summary = Vec::new();
        assert_eq!(selected(&threads, Some(1), &mut summary).unwrap().thread_id, 18);
        assert!(summary.pop().unwrap().contains("MissingContext"));
        assert!(selected(&threads, None, &mut summary).is_none());
        assert!(summary.pop().unwrap().contains("no requesting thread"));
    }

    /// A single context frame at a known call site. No caller recovery or frame pointers
    /// are needed to compare the minidump walk with the panic report's return-address path.
    #[test]
    fn an_exact_cached_build_resolves_the_same_inline_chain_as_a_panic() {
        use crate::store::Store;
        use minidump::system_info::{Cpu, Os};
        use minidump::{MinidumpContext, MinidumpContextValidity, MinidumpModule, MinidumpRawContext};

        let dir = std::env::temp_dir().join(format!("sapphire-symbols-inline-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Store { root: dir.clone() };
        let module = crate::Module {
            format: crate::Format::Elf,
            arch: "x86_64",
            debug_file: "game".into(),
            debug_id: crate::DebugId { guid: [0xab; 16], age: 0 },
            code_id: String::new(),
        };
        let packaged = Packaged { module: module.clone(), symbols: dir.join("game") };
        let mut newer = packaged.clone();
        newer.module.debug_id.guid = [0xcd; 16];
        let sym = dir.join(module.store_path());
        std::fs::create_dir_all(sym.parent().unwrap()).unwrap();

        // A UTF-16 module name, then a CodeView ELF build ID for the original binary.
        let mut bytes = b"\x08\0\0\0g\0a\0m\0e\0LEpB".to_vec();
        bytes.extend_from_slice(&module.debug_id.guid);
        let mut raw = MinidumpModule::new(0x1000, 0x100, "game").raw;
        raw.cv_record.rva = 12;
        raw.cv_record.data_size = 20;
        let image = MinidumpModule::read(raw, &bytes, minidump::Endian::Little, None).unwrap();
        let modules = MinidumpModuleList::from_modules(vec![image]);
        let info = minidump_unwind::SystemInfo {
            os: Os::Linux,
            cpu: Cpu::X86_64,
            cpu_count: 1,
            os_version: None,
            os_build: None,
            cpu_info: None,
            cpu_microcode_version: None,
        };
        for cached in [false, true] {
            if cached {
                std::fs::write(&sym, format!(
                    "MODULE Linux x86_64 {} game\nFILE 0 game.rs\nINLINE_ORIGIN 0 middle\nINLINE_ORIGIN 1 inner\n\
                     FUNC 10 20 0 outer\nINLINE 0 3 0 0 10 10\nINLINE 1 6 0 1 10 10\n10 10 9 0\n",
                    module.debug_id
                )).unwrap();
            }
            let reader = Reader::new(std::slice::from_ref(&newer), &store);
            reader.module("game", &module.debug_id.to_string()).unwrap();
            let provider =
                Named { symbolizer: &reader.symbolizer, packaged: reader.packaged, bases: BTreeMap::new() };
            let context = minidump::format::CONTEXT_AMD64 { rip: 0x1010, ..Default::default() };
            let mut stack = CallStack::with_context(MinidumpContext {
                raw: MinidumpRawContext::Amd64(context),
                valid: MinidumpContextValidity::All,
            });
            block_on(minidump_unwind::walk_stack(0, (), &mut stack, None, &modules, &info, &provider));
            let dumped = &thread(&stack, &provider, &reader).frames[0];
            let summary = reader.other_builds.into_inner().into_values().next().unwrap().summary();
            if !cached {
                assert!(summary.contains("No symbols resolved"), "{summary}");
                assert!(dumped.location.function.is_none());
                continue;
            }
            assert!(summary.contains("Resolved 1 of 1"), "{summary}");
            let reader = Reader::new(std::slice::from_ref(&packaged), &store);
            let report = format!(
                "Sapphire panic report v2\napp: game\nrelease: 1\nrun: test\npid: 31\nthread: main\n\
                 location: game.rs:9:1\nunix_time_ms: 1700000000000\nuptime_ms: 1\n\nmodules:\n\
                 0x1000 {} game\n\nframes:\n0x1011\n\nmessage:\nboom\n\nbacktrace:\n",
                module.debug_id
            );
            let reported = &super::super::panic::read(&report, &reader).unwrap().threads[0].frames[0];
            // The same PC in a split mapping starting ten bytes later. The provider and
            // the offset shown to the developer must both use the verified image base.
            let mut split = modules.iter().next().unwrap().clone();
            split.raw.base_of_image += 10;
            let mut adjusted = Named {
                symbolizer: &reader.symbolizer,
                packaged: reader.packaged,
                bases: BTreeMap::from([(split.base_address(), Some(0x1000))]),
            };
            let mut found = super::super::Found { instruction: 0x1010, ..Default::default() };
            block_on(adjusted.fill_symbol(&split, &mut found)).unwrap();
            assert_eq!(found.location, reported.location);
            stack.frames[0].module = Some(split.clone());
            assert_eq!(thread(&stack, &adjusted, &reader).frames[0].module, Some(("game".into(), 0x10)));
            adjusted.bases.insert(split.base_address(), None);
            assert!(block_on(adjusted.fill_symbol(&split, &mut found)).is_err());
            assert!(thread(&stack, &adjusted, &reader).frames[0].module.is_none());
            let names: Vec<_> = dumped.inlined.iter().map(|f| f.function.as_deref()).collect();
            assert_eq!(names, [Some("inner"), Some("middle")]);
            assert_eq!(dumped.inlined, reported.inlined);
            assert_eq!(dumped.location, reported.location);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
