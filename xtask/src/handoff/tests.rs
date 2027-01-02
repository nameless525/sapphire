use super::*;
use crate::test_repo::Repo;

const M7: &str = "docs/m7/designs/tools";

fn read(path: &str) -> String {
    fs::read_to_string(workspace::root().join(path)).unwrap()
}

fn contract() -> Contract {
    toml::from_str(&read(CONTRACT)).unwrap()
}

/// The words of the Python string that follows `start`, in order.
fn words<'a>(source: &'a str, start: &str, end: &str) -> Vec<&'a str> {
    let from = source.find(start).unwrap_or_else(|| panic!("no `{start}`")) + start.len();
    let text = &source[from..][..source[from..].find(end).unwrap()];
    text.split(|c: char| !c.is_ascii_alphanumeric()).filter(|word| !word.is_empty()).collect()
}

/// What needs no Git: runs in every checkout, so a version nobody reserved fails here before CI.
#[test]
fn this_checkout_keeps_to_the_contract() {
    let contract = contract();
    let mut problems = Vec::new();
    contract.check_text(&workspace::root(), &mut problems);
    contract.check_versions_here(&workspace::root(), &mut problems);
    assert!(problems.is_empty(), "{CONTRACT}:\n{}", problems.join("\n"));
}

/// A row that left the contract would end its check in silence. The 42 cooked kinds are held to the tag's enum.
#[test]
fn the_contract_keeps_its_rows() {
    let contract = contract();
    let others = contract.versions.iter().filter(|(_, format)| format.kind.is_none());
    assert_eq!(
        others.map(|(name, _)| name.as_str()).collect::<Vec<_>>(),
        [
            "Animation graph document",
            "Checksum layout",
            "Checksum layout with an assist",
            "Dialogue document",
            "Effect library",
            "Foliage document",
            "Game's progress",
            "Input layout",
            "Live link",
            "Pack",
            "Player's settings",
            "Release manifest",
            "Replay file",
            "Save slot",
            "Terrain tile file",
            "Timeline document",
            "Zone document",
            "Zone's simulation half",
        ],
        "{CONTRACT}'s header says when a format's row may go"
    );
    assert!(contract.objects.keys().eq([
        "Cargo.lock",
        "crates/sapphire_body_pose/tests/fixtures/graphs",
        "crates/sapphire_gameplay/baked/zones",
        "tests/golden",
        "tests/replays",
        "tests/saves",
    ]));
}

/// The plan's tools keep the same inputs, reservations and kinds. A change to one needs both.
#[test]
fn the_contract_agrees_with_the_plans_tools() {
    let contract = contract();
    let source = read(&format!("{M7}/m7.py"));
    let ids: BTreeSet<&str> = words(&source, "\nM6_IDS = set(", ".split").into_iter().collect();
    assert!(contract.inputs.keys().eq(&ids), "m7.py's M6_IDS are {ids:?}");
    assert_eq!(ids.len(), 46);

    let source = read(&format!("{M7}/m7_release_review.py"));
    for (place, table) in [(0, "WRITERS"), (1, "LATER_WRITERS"), (2, "THIRD_WRITERS")] {
        let opening = format!("\n{table} = {{");
        let from = source.find(&opening).unwrap() + opening.len();
        let writers: BTreeMap<u32, u32> = source[from..source[from..].find('}').unwrap() + from]
            .split(',')
            .filter_map(|pair| pair.split_once(':'))
            .map(|(kind, version)| (kind.trim().parse().unwrap(), version.trim().parse().unwrap()))
            .collect();
        let reserved = contract
            .versions
            .values()
            .filter_map(|format| Some((format.kind?, format.next.get(place)?.version)));
        assert_eq!(
            reserved.collect::<BTreeMap<_, _>>(),
            writers,
            "reservation {place} of each kind in {CONTRACT} and m7_release_review.py's {table}: the contract's \
             header lists what to change together"
        );
    }

    // The plan's tools have the numbers and not whose they are, and a zone's go to two packages: its props, and
    // those of several parts, come before what can be done with them.
    let reserved = |format: &str| -> Vec<(u32, &str)> {
        contract.versions[format].next.iter().map(|next| (next.version, next.package.as_str())).collect()
    };
    assert_eq!(reserved("Zone"), [(34, "D3"), (35, "D3"), (36, "I9")]);
    assert_eq!(reserved("Zone document"), [(3, "D3")]);

    let source = read(&format!("{M7}/test_m7_registry.py"));
    let mut names: Vec<String> =
        words(&source, "\nNEW_NAMES = (", ")").into_iter().map(str::to_owned).collect();
    // A number that was given out and is free again has no name there, and holds its place in the contract. From the
    // lowest up, each goes where it belongs.
    let free: BTreeSet<u32> =
        words(&source, "\nFREE = {", "}").into_iter().map(|number| number.parse().unwrap()).collect();
    for number in free {
        names.insert((number - contract.kinds.first_new) as usize, format!("Free{number}"));
    }
    assert_eq!(contract.kinds.new, names);
}

/// A small release and its contract: two formats, one input, every gate.
struct Release {
    repo: Repo,
    contract: String,
}

impl Release {
    fn new() -> Self {
        let repo = Repo::new();
        let write = |path: &str, text: &str| {
            let path = repo.0.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        let commit = |message: &str| {
            repo.git(&["add", "-A"]);
            repo.git(&["commit", "-q", "--no-verify", "-m", message]);
            repo.git(&["rev-parse", "HEAD"])
        };
        repo.git(&["config", "core.autocrlf", "false"]);
        write("Cargo.lock", "version = 4\n");
        write("mesh.rs", MESH);
        write("link.rs", "pub const LINK: u32 = 9;\n");
        write("kind.rs", "pub enum AssetKind {\n    Mesh = 1,\n}\n");
        write("tests/replays/fight.sreplay", "a fight");
        write(M6_PLAN, "| A1 | an inventory's row |\n| A1 | **Contacts.** As built. |\n");
        write(
            M7_PLAN,
            "<a id=\"pkg-l1\"></a> <a id=\"pkg-ed3\"></a> <a id=\"pkg-vx4\"></a> <a id=\"pkg-an0\"></a>\n",
        );
        let pin = commit("the planning pin");
        write("mesh.rs", &MESH.replace("18", "19"));
        let release = commit("the release");
        repo.git(&["tag", "-a", "v9.0.0", "-m", "the release"]);
        let id = |spec: &str| repo.git(&["rev-parse", spec]);
        let row = Git { root: &repo.0 }.hash("| A1 | **Contacts.** As built. |").unwrap();
        let evidence =
            format!("evidence = [{{ ran = \"a test\", where = \"{M6_PLAN}#a1\", at = \"{release}\" }}]");
        let mut contract = format!(
            "planning_pin = \"{pin}\"\n\
             [tag]\nname = \"v9.0.0\"\nobject = \"{}\"\ncommit = \"{release}\"\n\
             [objects]\n\"tests/replays\" = \"{}\"\n\
             [kinds]\nfile = \"kind.rs\"\nfirst_new = 64\nnew = [\"Field\", \"Biome\"]\n\
             [versions]\n\
             Mesh = {{ kind = 1, file = \"mesh.rs\", constant = \"Mesh::VERSION\", pin = 18, tag = 19, \
             next = [{{ version = 20, package = \"L1\" }}] }}\n\
             Link = {{ file = \"link.rs\", constant = \"LINK\", pin = 9, tag = 9 }}\n\
             [inputs.A1]\nstate = \"built\"\nrow = \"{row}\"\n\
             decision = \"Taken.\"\n",
            id("refs/tags/v9.0.0"),
            id("HEAD:tests/replays"),
        );
        for gate in GATES {
            contract += &match gate {
                "exit-test-6" => format!(
                    "[gates.accepted.{gate}]\nwhat = \"a miss\"\nby = \"the maintainer\"\non = \"a day\"\n\
                     owners = [\"AN0\"]\n{evidence}\n"
                ),
                "w10-timing" => format!(
                    "[gates.deferred.{gate}]\nwhat = \"a timing\"\nwhy = \"no machine\"\nsettled_by = \"a run\"\n\
                     stops = [\"AN0\"]\n"
                ),
                _ => format!("[gates.met.{gate}]\nwhat = \"done\"\n{evidence}\n"),
            };
        }
        // What M7 commits after the release.
        write("later.txt", "M7");
        commit("later");
        Self { repo, contract }
    }

    fn edit(&mut self, from: &str, to: &str) {
        assert!(self.contract.contains(from), "no `{from}` in:\n{}", self.contract);
        self.contract = self.contract.replacen(from, to, 1);
    }

    fn write(&self, path: &str, text: &str) {
        fs::write(self.repo.0.join(path), text).unwrap();
    }

    fn verify(&self) -> Result<String, Vec<String>> {
        verify(&self.repo.0, &self.contract, "v9.0.0", true).unwrap()
    }

    /// The one problem there is, which says each of `words`.
    #[track_caller]
    fn refuses(&self, words: &[&str]) {
        let problems = self.verify().unwrap_err();
        assert_eq!(problems.len(), 1, "{problems:#?}");
        for word in words {
            assert!(problems[0].contains(word), "no `{word}` in: {}", problems[0]);
        }
    }
}

const MESH: &str = "impl Versioned for Mesh {\n    /// 18: tangents.\n    const VERSION: u32 = 18;\n}\n\n\
                    mod tests {\n    impl Versioned for Mesh {\n        const VERSION: u32 = 1;\n    }\n}\n";

#[test]
fn a_release_that_matches_gets_a_receipt() {
    let release = Release::new();
    let receipt = release.verify().unwrap();
    let head = release.repo.git(&["rev-parse", "HEAD"]);
    let contract = Git { root: &release.repo.0 }.hash(&release.contract).unwrap();
    for part in [
        &head,
        &contract,
        "v9.0.0",
        "Written by M7: none yet",
        "1 decided: 1 built, 0 killed unbuilt; 0 leave",
        "accepted by the maintainer on a day, owned by AN0",
        "can't close: AN0",
    ] {
        assert!(receipt.contains(part), "no `{part}` in:\n{receipt}");
    }
    let warning = "tracked files that differ";
    release.write("untracked.txt", "a note");
    assert!(!release.verify().unwrap().contains(warning));
    release.write("later.txt", "M7, edited");
    assert!(release.verify().unwrap().contains(warning));
}

#[test]
fn a_tag_that_is_not_the_releases_is_refused() {
    let release = Release::new();
    let git = |args: &[&str]| release.repo.git(args);
    let error = verify(&release.repo.0, &release.contract, "v9.0.1", true).unwrap_err();
    assert!(error.to_string().contains("nothing about v9.0.1"), "{error}");

    // The same commit under a tag made again, then a tag moved to another commit.
    let object = git(&["rev-parse", "refs/tags/v9.0.0"]);
    let commit = git(&["rev-parse", "v9.0.0^{commit}"]);
    git(&["tag", "-f", "-a", "v9.0.0", "-m", "made again", &commit]);
    release.refuses(&["moved or made again", &object, "git fetch --force origin tag v9.0.0"]);
    git(&["tag", "-f", "-a", "v9.0.0", "-m", "the release", "HEAD"]);
    release.refuses(&["moved or made again", &object]);

    git(&["tag", "-f", "v9.0.0", &commit]);
    release.refuses(&[&format!("v9.0.0 is commit {commit}"), "git fetch --force origin tag v9.0.0"]);

    git(&["tag", "-d", "v9.0.0"]);
    git(&["branch", "v9.0.0", &commit]);
    release.refuses(&["there is no tag v9.0.0", "a branch of that name doesn't count"]);

    git(&["update-ref", "refs/tags/other", &object]);
    git(&["symbolic-ref", "refs/tags/v9.0.0", "refs/tags/other"]);
    release.refuses(&["another name for refs/tags/other"]);
}

#[test]
fn what_stood_at_the_tag_is_what_the_contract_says() {
    let mut release = Release::new();
    let replays = release.repo.git(&["rev-parse", "v9.0.0:tests/replays"]);
    let row = Git { root: &release.repo.0 }.hash("| A1 | **Contacts.** As built. |").unwrap();
    let other = "0123456789012345678901234567890123456789";
    let good = release.contract.clone();
    for (from, to, says) in [
        (replays.as_str(), other, "tests/replays is tree"),
        ("\"tests/replays\"", "\"tests/gone\"", "tests/gone isn't at v9.0.0"),
        ("pin = 18", "pin = 17", "Mesh is 18 in mesh.rs at"),
        (&row, other, "not the 0123456789"),
        ("[inputs.A1]", "[inputs.A2]", "input A2 has no row"),
    ] {
        release.edit(from, to);
        release.refuses(&[says]);
        release.contract.clone_from(&good);
    }
    // The working tree's files stand for nothing at the tag.
    release.write("tests/replays/fight.sreplay", "another fight");
    release.write(M6_PLAN, "");
    release.verify().unwrap();
}

#[test]
fn a_version_is_the_last_one_written() {
    let mut release = Release::new();
    let mesh = |release: &Release, version: &str| {
        release.write("mesh.rs", &MESH.replace("18;", &format!("{version};")));
    };
    mesh(&release, "21");
    release.refuses(&["Mesh is 21", "nobody has reserved", "M6's 19", "the next free number"]);
    mesh(&release, "20");
    release.refuses(&["the number reserved for L1", "`written = true`", "a number of its own"]);
    release.edit("package = \"L1\" }", "package = \"L1\", written = true }");
    assert!(release.verify().unwrap().contains("Written by M7: Mesh 20 (L1)"));
    mesh(&release, "19");
    release.refuses(&["Mesh is 19", "L1's 20", "up to main"]);

    // A second package's, before and after it's written. Neither tells it to undo the first's.
    mesh(&release, "21");
    release.refuses(&["nobody has reserved", "L1's 20", "the next free number"]);
    release.edit("written = true }", "written = true }, { version = 21, package = \"VX4\" }");
    release.refuses(&["the number reserved for VX4", "`written = true`"]);
    mesh(&release, "20");
    release.verify().unwrap();
    release.edit("package = \"VX4\"", "package = \"VX4\", written = true");
    release.refuses(&["Mesh is 20", "VX4's 21", "up to main"]);
    mesh(&release, "21");
    assert!(release.verify().unwrap().contains("Written by M7: Mesh 20 (L1), Mesh 21 (VX4)"));

    // A repair that is no package's.
    release.write("link.rs", "pub const LINK: u32 = 10;\n");
    release.refuses(&["Link is 10", "for `repair`", "whose header lists what else"]);
    let reserve = |package: &str| {
        format!("tag = 9, next = [{{ version = 10, package = \"{package}\", written = true }}] }}")
    };
    release.edit("tag = 9 }", &reserve("mend"));
    release.refuses(&["Link names mend, which isn't a package"]);
    release.edit(&reserve("mend"), &reserve("repair"));
    release.verify().unwrap();
}

#[test]
fn reservations_rise_in_the_order_they_are_written() {
    let mut release = Release::new();
    let good = release.contract.clone();
    let l1 = "{ version = 20, package = \"L1\" }";
    for next in [
        "{ version = 19, package = \"L1\" }",
        "{ version = 21, package = \"VX4\" }, { version = 20, package = \"L1\" }",
        "{ version = 20, package = \"L1\" }, { version = 20, package = \"VX4\" }",
    ] {
        release.edit(l1, next);
        release.refuses(&["Mesh's reservations", "takes a new number, last"]);
        release.contract.clone_from(&good);
    }
    release.write("mesh.rs", &MESH.replace("18;", "21;"));
    release.edit(l1, &format!("{l1}, {{ version = 21, package = \"VX4\", written = true }}"));
    release.refuses(&["Mesh's reservations", "the written ones come first"]);
}

#[test]
fn a_format_that_moved_or_was_renamed_says_where_it_is() {
    let mut release = Release::new();
    fs::rename(release.repo.0.join("link.rs"), release.repo.0.join("protocol.rs")).unwrap();
    release.refuses(&["link.rs doesn't declare `LINK: u32` once", "`now_file`"]);
    release.edit("file = \"link.rs\"", "file = \"link.rs\", now_file = \"protocol.rs\"");
    release.verify().unwrap();
    release.write("protocol.rs", "pub const PROTOCOL: u32 = 9;\n");
    release.refuses(&["`LINK: u32`", "`now_constant`"]);
    release.edit("constant = \"LINK\"", "constant = \"LINK\", now_constant = \"PROTOCOL\"");
    release.verify().unwrap();
    release.write("protocol.rs", "pub const PROTOCOL: u32 = BASE + 1;\n");
    release.refuses(&["PROTOCOL in protocol.rs isn't a plain number", "write the number"]);
}

#[test]
fn a_kind_keeps_its_number_and_a_new_one_takes_its_own() {
    let release = Release::new();
    let kinds = |rows: &str| release.write("kind.rs", &format!("pub enum AssetKind {{\n{rows}}}\n"));
    kinds("    Mesh = 1,\n    Biome = 65,\n");
    assert!(release.verify().unwrap().contains("Written by M7: kind 65 Biome"));
    kinds("    Mesh = 1,\n    Biome = 64,\n");
    release.refuses(&["64 is reserved for Field"]);
    kinds("    Mesh = 1,\n    Biome = 43,\n");
    release.refuses(&["asset kind 43 (Biome", "64 to 65"]);
    kinds("    Mesh = 2,\n");
    release.refuses(&["asset kind 1 is Mesh"]);
    kinds("    /// A mesh.\n    #[default]\n\n    // The first.\n    Mesh = 1,\n");
    release.verify().unwrap();
    for line in [
        "Biome = 43, // borrowed",
        "Biome,",
        "Biome = 0x41,",
        "Biome = 65, Field = 64,",
        "Biome = 65",
        "#[x] Biome,",
    ] {
        kinds(&format!("    Mesh = 1,\n    {line}\n"));
        release.refuses(&[&format!("kind.rs has `{line}` among the asset kinds")]);
    }
}

#[test]
fn a_gate_says_what_it_rests_on_or_what_it_stops() {
    let mut release = Release::new();
    let good = release.contract.clone();
    let evidence = &good[good.find("evidence = [").unwrap()..];
    let evidence = &evidence[..evidence.find('\n').unwrap()];
    let commit = release.repo.git(&["rev-parse", "v9.0.0^{commit}"]);
    let at = format!("at = \"{commit}\"");
    for (from, to, says) in [
        (evidence, "evidence = []", "gate a5c has no evidence"),
        (&at, "at = \"HEAD\"", "`HEAD`, which isn't a commit's ID"),
        (&at, "at = \"0123456789\"", "`0123456789`, which isn't a commit of this checkout's history"),
        (
            "where = \"docs/m6-plan.md#a1\"",
            "where = \"docs/gone.md\"",
            "`docs/gone.md`, which isn't a file here or at v9.0.0",
        ),
        ("stops = [\"AN0\"]", "stops = []", "gate w10-timing is deferred and stops no package"),
        ("owners = [\"AN0\"]", "owners = [\"AN9\"]", "AN9, which isn't a package"),
        ("owners = [\"AN0\"]", "owners = []", "is accepted and nobody owns it"),
        ("[gates.met.z3-reviews]", "[gates.met.other]", "gate z3-reviews is missing"),
        ("[gates.met.z3-reviews]", "[gates.met.w10-timing]", "gate w10-timing is in two states"),
    ] {
        release.edit(from, to);
        let problems = release.verify().unwrap_err();
        assert!(problems.iter().any(|problem| problem.contains(says)), "no `{says}` in {problems:#?}");
        release.contract.clone_from(&good);
    }

    // A commit on another branch is in this clone and may not be in the next. A note says what it is.
    release.repo.git(&["checkout", "-q", "-b", "other"]);
    release.repo.commit("elsewhere");
    let elsewhere = release.repo.git(&["rev-parse", "HEAD"]);
    release.repo.git(&["checkout", "-q", "main"]);
    release.edit(&at, &format!("at = \"{elsewhere}\""));
    release.refuses(&[&elsewhere, "say in its `note` what it is"]);
    release.edit(&elsewhere, &format!("{elsewhere}\", note = \" "));
    release.refuses(&["say in its `note` what it is"]);
    release.edit("note = \" \"", "note = \"another machine's\"");
    release.verify().unwrap();

    // A record that M7 retires is still at the tag.
    fs::remove_file(release.repo.0.join(M6_PLAN)).unwrap();
    release.verify().unwrap();
}

#[test]
fn the_checkout_descends_from_the_tag_with_its_lock_committed() {
    let release = Release::new();
    release.write("Cargo.lock", "version = 5\n");
    release.refuses(&["Cargo.lock isn't the one HEAD holds"]);
    fs::remove_file(release.repo.0.join("Cargo.lock")).unwrap();
    release.refuses(&["Cargo.lock isn't the one HEAD holds: it's gone"]);
    release.repo.git(&["checkout", "-q", "Cargo.lock"]);
    // A lock that M7 changes and commits is its own to change.
    release.write("Cargo.lock", "version = 5\n");
    release.repo.git(&["commit", "-q", "--no-verify", "-am", "a dependency"]);
    release.verify().unwrap();

    let unlocked = verify(&release.repo.0, &release.contract, "v9.0.0", false).unwrap().unwrap_err();
    assert!(unlocked.len() == 1 && unlocked[0].contains(COMMAND), "{unlocked:#?}");

    release.repo.git(&["checkout", "-q", "--detach", "v9.0.0~1"]);
    release.write("mesh.rs", &MESH.replace("18;", "19;"));
    release.refuses(&["HEAD doesn't descend from v9.0.0"]);
}

#[test]
fn every_problem_is_reported_at_once() {
    let mut release = Release::new();
    release.write("mesh.rs", &MESH.replace("18;", "25;"));
    release.write("Cargo.lock", "");
    release.edit("[gates.met.z3-reviews]", "[gates.met.other]");
    release.repo.git(&["tag", "-d", "v9.0.0"]);
    assert_eq!(release.verify().unwrap_err().len(), 4);
}

/// What a shallow clone can't read would otherwise be reported as wrong, a problem for each version.
#[test]
fn a_shallow_clone_is_told_what_to_fetch_and_nothing_else() {
    let release = Release::new();
    let git = |args: &[&str]| release.repo.git(args);
    let path = release.repo.0.to_str().unwrap().replace('\\', "/");
    git(&["clone", "-q", "--depth", "1", &format!("file:///{}", path.trim_start_matches('/')), "clone"]);
    git(&["-C", "clone", "fetch", "-q", "--depth", "1", "origin", "tag", "v9.0.0"]);
    let clone = release.repo.0.join("clone");
    fs::write(clone.join("mesh.rs"), MESH.replace("18;", "25;")).unwrap();
    let verify = || verify(&clone, &release.contract, "v9.0.0", true).unwrap();
    let problems = verify().unwrap_err();
    assert!(problems.len() == 1 && problems[0].contains("git fetch --unshallow --tags"), "{problems:#?}");

    git(&["-C", "clone", "fetch", "-q", "--unshallow", "--tags"]);
    let problems = verify().unwrap_err();
    assert!(problems.len() == 1 && problems[0].contains("Mesh is 25"), "{problems:#?}");
}

/// A clone without the files' contents fetches the ones it's asked for.
#[test]
fn a_partial_clone_holds() {
    let release = Release::new();
    let git = |args: &[&str]| release.repo.git(args);
    git(&["config", "uploadpack.allowFilter", "true"]);
    let path = release.repo.0.to_str().unwrap().replace('\\', "/");
    let url = format!("file:///{}", path.trim_start_matches('/'));
    git(&["clone", "-q", "--filter=blob:none", &url, "clone"]);
    let missing = git(&["-C", "clone", "rev-list", "--objects", "--all", "--missing=print"]);
    assert!(missing.contains("\n?"), "the clone has everything:\n{missing}");
    verify(&release.repo.0.join("clone"), &release.contract, "v9.0.0", true).unwrap().unwrap();
}

#[test]
fn a_constant_is_read_where_it_is_declared_once() {
    let source = "pub(crate) const FORMAT: u32 = 1;\nconst OLD_FORMAT: u32 = 2;\n\nimpl Actions {\n    #[inline]\n    \
                  pub const LAYOUT: u32 = 3;\n}\n\nimpl Versioned for Actions {\n    const VERSION: u32 = 4;\n}\n\n\
                  impl Versioned for ActionsV1 {\n    const VERSION: u32 = 5;\n}\n";
    for (constant, values) in [
        ("FORMAT", &[Some(1)][..]),
        ("OLD_FORMAT", &[Some(2)]),
        ("Actions::LAYOUT", &[Some(3)]),
        ("Actions::VERSION", &[Some(4)]),
        ("ActionsV1::VERSION", &[Some(5)]),
        ("LAYOUT", &[]),
        ("Actions::FORMAT", &[]),
    ] {
        assert_eq!(declared(source, constant), values, "{constant}");
    }
    assert_eq!(declared("const A: u32 = 1;\nconst A: u32 =\n", "A"), [Some(1), None]);
}
