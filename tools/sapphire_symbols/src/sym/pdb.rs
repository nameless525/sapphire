//! A PDB, read with `pdb`: each module's procedures, the calls inlined into them and their lines, and the public
//! symbols.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::ops::Range;
use std::path::Path;

use pdb::{
    AddressMap, FallibleIterator as _, IdData, IdIndex, IdInformation, LineInfo, LineProgram, StringTable,
    SymbolData, TypeData, TypeIndex, TypeInformation,
};

use super::{Dump, Inline, Line, same_id};
use crate::Module;

/// Reads the PDB at `path`, which must carry `module`'s ID, into `dump`.
pub(super) fn read(path: &Path, module: &Module, dump: &mut Dump) -> anyhow::Result<()> {
    let (mut pdb, id) = crate::open_pdb(path)?;
    same_id(id, module)?;
    let address_map = pdb.address_map()?;
    let strings = pdb.string_table()?;
    let (ids, types) = (pdb.id_information()?, pdb.type_information()?);
    let names = inlined_names(&ids, &types)?;
    let debug = pdb.debug_information()?;
    let mut modules = debug.modules()?;
    while let Some(unit) = modules.next()? {
        let Some(info) = pdb.module_info(&unit)? else { continue };
        let program = info.line_program()?;
        let mut inlinees = HashMap::new();
        let mut iter = info.inlinees()?;
        while let Some(inlinee) = iter.next()? {
            inlinees.insert(inlinee.index(), inlinee);
        }
        let mut symbols = info.symbols()?;
        while let Some(symbol) = symbols.next()? {
            let Ok(SymbolData::Procedure(procedure)) = symbol.parse() else { continue };
            let Some(start) = procedure.offset.to_rva(&address_map) else { continue };
            let range = u64::from(start.0)..u64::from(start.0) + u64::from(procedure.len);
            let mut source = Source { address_map: &address_map, strings: &strings, program: &program, dump };
            let mut lines = Vec::new();
            let mut unread = source.lines(program.lines_for_symbol(procedure.offset), &mut lines).err();
            extend_to_next(&mut lines, range.end);

            // The procedure's own lines have an inlined call's at the line it was called from, and so has each
            // inlined call's for those inside it.
            let own = Innermost::of(&lines);
            let mut innermost = own.clone();
            let mut outer = vec![lines];
            let mut inlines = Vec::new();
            let mut open = 1;
            while open > 0
                && let Some(symbol) = symbols.next()?
            {
                if symbol.ends_scope() {
                    open -= 1;
                    // An inlined call's end: what follows is its caller's.
                    if matches!(symbol.parse(), Ok(SymbolData::InlineSiteEnd)) {
                        outer.pop();
                    }
                    continue;
                }
                open += usize::from(symbol.starts_scope());
                let Ok(SymbolData::InlineSite(site)) = symbol.parse() else { continue };
                let mut lines = Vec::new();
                if let Some(inlinee) = inlinees.get(&site.inlinee) {
                    let read = source.lines(inlinee.lines(procedure.offset, &site), &mut lines);
                    unread = unread.or(read.err());
                    extend_to_next(&mut lines, range.end);
                }
                if let Some(first) = lines.first() {
                    let caller = outer.last().and_then(|lines| line_at(lines, first.address));
                    let name = names.get(&site.inlinee).map_or("<unnamed>", String::as_str);
                    inlines.push(Inline {
                        depth: u32::try_from(outer.len() - 1).expect("calls nest less than 4 billion deep"),
                        call_line: caller.map_or(0, |line| line.line),
                        call_file: caller
                            .map_or_else(|| source.dump.files.id("<unknown>".into()), |line| line.file),
                        origin: source.dump.origins.id(Cow::Borrowed(name)),
                        ranges: lines.iter().map(|line| line.address..line.address + line.size).collect(),
                    });
                }
                for line in &lines {
                    innermost.add(*line);
                }
                outer.push(lines);
            }
            let name = super::demangle(&procedure.name.to_string());
            // Which call holds what is a guess once one can't be read, so none of the procedure's is written.
            if let Some(error) = unread {
                (innermost, inlines) = (own, Vec::new());
                dump.unread(&name, &error);
            }
            let lines: Vec<Line> = innermost.0.into_values().filter(|line| line.line != 0).collect();
            dump.add_function(range, &name, &lines, &inlines);
        }
    }
    let executable: Vec<Range<u64>> = pdb
        .sections()?
        .unwrap_or_default()
        .iter()
        .filter(|section| section.characteristics.execute())
        .map(|section| {
            let start = u64::from(section.virtual_address);
            start..start + u64::from(section.virtual_size)
        })
        .collect();
    let globals = pdb.global_symbols()?;
    // Assembly's names needn't be said to be functions, and ring's aren't, so a name is code's if it's where code is.
    // One that is said to be goes first, since the first name at an address is the one kept.
    for function in [true, false] {
        let mut iter = globals.iter();
        while let Some(symbol) = iter.next()? {
            if let Ok(SymbolData::Public(public)) = symbol.parse()
                && public.function == function
                && let Some(address) = public.offset.to_rva(&address_map)
                && executable.iter().any(|section| section.contains(&u64::from(address.0)))
            {
                dump.add_public(u64::from(address.0), &public.name.to_string());
            }
        }
    }
    Ok(())
}

/// What turns a PDB's line into a `.sym`'s.
struct Source<'a, 'pdb, 'module> {
    address_map: &'a AddressMap<'pdb>,
    strings: &'a StringTable<'pdb>,
    program: &'a LineProgram<'module>,
    dump: &'a mut Dump,
}

impl Source<'_, '_, '_> {
    /// Adds `from`'s lines to `lines`, up to one that can't be read.
    fn lines(
        &mut self,
        mut from: impl pdb::FallibleIterator<Item = LineInfo, Error = pdb::Error>,
        lines: &mut Vec<Line>,
    ) -> anyhow::Result<()> {
        while let Some(line) = from.next()? {
            lines.extend(self.line(&line)?);
        }
        Ok(())
    }

    /// `line`, with no size where it doesn't say one. Nothing if it says it has none, as a call that left no code
    /// does (a fence).
    fn line(&mut self, line: &LineInfo) -> anyhow::Result<Option<Line>> {
        if line.length == Some(0) {
            return Ok(None);
        }
        let Some(address) = line.offset.to_rva(self.address_map) else { return Ok(None) };
        let path = self.program.get_file_info(line.file_index)?.name.to_string_lossy(self.strings)?;
        Ok(Some(Line {
            address: u64::from(address.0),
            size: line.length.map_or(0, u64::from),
            line: u64::from(line.line_start),
            file: self.dump.files.id(path),
        }))
    }
}

/// Sorts `lines`, and has each with no length run to the next, or to `end`, its procedure's.
fn extend_to_next(lines: &mut Vec<Line>, end: u64) {
    lines.sort_by_key(|line| line.address);
    for index in 0..lines.len() {
        if lines[index].size == 0 {
            let next = lines.get(index + 1).map_or(end, |next| next.address);
            lines[index].size = next.saturating_sub(lines[index].address);
        }
    }
    lines.retain(|line| line.size > 0);
}

/// The line of `lines` (sorted) at `address`.
fn line_at(lines: &[Line], address: u64) -> Option<Line> {
    let after = lines.partition_point(|line| line.address <= address);
    lines[..after].last().filter(|line| address < line.address + line.size).copied()
}

/// Lines by address with none over another: each one added covers what was there.
#[derive(Clone, Default)]
struct Innermost(BTreeMap<u64, Line>);

impl Innermost {
    fn of(lines: &[Line]) -> Self {
        let mut innermost = Self::default();
        lines.iter().for_each(|line| innermost.add(*line));
        innermost
    }

    fn add(&mut self, line: Line) {
        let end = line.address + line.size;
        self.split(line.address);
        self.split(end);
        let covered: Vec<u64> = self.0.range(line.address..end).map(|(&start, _)| start).collect();
        for start in covered {
            self.0.remove(&start);
        }
        self.0.insert(line.address, line);
    }

    /// Cuts the line that runs over `at` in two there.
    fn split(&mut self, at: u64) {
        if let Some((_, line)) = self.0.range_mut(..at).next_back()
            && line.address + line.size > at
        {
            let rest = Line { address: at, size: line.address + line.size - at, ..*line };
            line.size = at - line.address;
            self.0.insert(at, rest);
        }
    }
}

/// The name of every function the PDB may say was inlined, with its namespace or its type's name.
fn inlined_names(
    ids: &IdInformation<'_>,
    types: &TypeInformation<'_>,
) -> anyhow::Result<HashMap<IdIndex, String>> {
    let mut type_names: HashMap<TypeIndex, String> = HashMap::new();
    let mut iter = types.iter();
    while let Some(item) = iter.next()? {
        let name = match item.parse() {
            Ok(TypeData::Class(class)) => class.name,
            Ok(TypeData::Union(union)) => union.name,
            Ok(TypeData::Enumeration(enumeration)) => enumeration.name,
            _ => continue,
        };
        type_names.insert(item.index(), name.to_string().into_owned());
    }
    let mut scopes: HashMap<IdIndex, String> = HashMap::new();
    let mut names = HashMap::new();
    let mut iter = ids.iter();
    // A record names only those before it.
    while let Some(item) = iter.next()? {
        let (scope, name) = match item.parse() {
            Ok(IdData::String(text)) => {
                scopes.insert(item.index(), text.name.to_string().into_owned());
                continue;
            }
            Ok(IdData::Function(function)) => {
                (function.scope.and_then(|scope| scopes.get(&scope)), function.name)
            }
            Ok(IdData::MemberFunction(function)) => (type_names.get(&function.parent), function.name),
            _ => continue,
        };
        let name = match scope {
            Some(scope) => format!("{scope}::{name}"),
            None => name.to_string().into_owned(),
        };
        names.insert(item.index(), name);
    }
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_inner_line_covers_an_outer_one_and_leaves_its_ends() {
        let line = |address, size, line| Line { address, size, line, file: 0 };
        let mut lines = Innermost::default();
        for added in [line(0, 10, 1), line(10, 10, 2), line(5, 10, 3), line(7, 1, 4), line(30, 2, 5)] {
            lines.add(added);
        }
        let lines: Vec<Line> = lines.0.into_values().collect();
        let expected =
            [line(0, 5, 1), line(5, 2, 3), line(7, 1, 4), line(8, 7, 3), line(15, 5, 2), line(30, 2, 5)];
        assert_eq!(lines, expected);
        assert_eq!(line_at(&lines, 7), Some(line(7, 1, 4)));
        assert_eq!(line_at(&lines, 14), Some(line(8, 7, 3)));
        assert_eq!(line_at(&lines, 20), None);
        assert_eq!(line_at(&lines, 32), None);
    }
}
