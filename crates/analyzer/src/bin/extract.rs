//! Builds what the browser's rust-analyzer loads, from the sandbox's Cargo project:
//!
//! ```text
//! extract <project dir> <out dir> <module.js> <module_bg.wasm>
//! ```
//!
//! It loads the project as rust-analyzer does (build scripts run, no proc-macro server), keeps the files
//! some crate's module tree reaches plus build-script output, and writes into `<out dir>`: one pack per
//! library source root, the crate graph, the wasm module and its bindings (each named by a hash of its
//! content, so browsers can cache them for good) and `manifest.json`, which names them.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use base_db::{CrateOrigin, SourceDatabase, TargetKind};
use codebox_analyzer::graph::{Crate, Dep, File, Graph, Kind, Origin, PROJECT_ROOT, Pack, PackRef};
use load_cargo::{LoadCargoConfig, ProcMacroServerChoice, load_workspace_at};
use project_model::{CargoConfig, RustLibSource};
use vfs::FileId;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [project, out, module, wasm] = args.as_slice() else {
        eprintln!("usage: extract <project dir> <out dir> <module.js> <module_bg.wasm>");
        std::process::exit(2);
    };
    let project = std::fs::canonicalize(project).expect("the project exists");
    let out = PathBuf::from(out);
    std::fs::create_dir_all(&out).expect("the output directory can be created");

    let cargo = CargoConfig {
        sysroot: Some(RustLibSource::Discover),
        ..CargoConfig::default()
    };
    let load = LoadCargoConfig {
        load_out_dirs_from_check: true,
        with_proc_macro_server: ProcMacroServerChoice::None,
        prefill_caches: false,
        num_worker_threads: 1,
        proc_macro_processes: 1,
    };
    let (db, vfs, _) = load_workspace_at(&project, &cargo, &load, &|_| {})
        .expect("rust-analyzer loads the project");
    let paths = Paths::new(&project);
    let (graph, packs) = extract(&db, &vfs, &paths);

    let mut graph = graph;
    for (index, pack) in packs.into_iter().enumerate() {
        let name = pack_name(&graph, index);
        let file = write_hashed(
            &out,
            &format!("pack-{name}"),
            "json",
            &serde_json::to_vec(&pack).unwrap(),
        );
        graph.packs[index] = PackRef { file };
    }
    let graph_file = write_hashed(&out, "graph", "json", &serde_json::to_vec(&graph).unwrap());
    let module_file = write_hashed(
        &out,
        "analyzer",
        "js",
        &std::fs::read(module).expect("the module"),
    );
    let wasm_file = write_hashed(
        &out,
        "analyzer",
        "wasm",
        &std::fs::read(wasm).expect("the wasm"),
    );
    let manifest =
        serde_json::json!({ "graph": graph_file, "module": module_file, "wasm": wasm_file });
    std::fs::write(out.join("manifest.json"), manifest.to_string()).unwrap();
    eprintln!(
        "wrote {} packs, {graph_file}, {module_file}, {wasm_file}",
        graph.packs.len()
    );
}

fn extract(db: &ide_db::RootDatabase, vfs: &vfs::Vfs, paths: &Paths) -> (Graph, Vec<Pack>) {
    let all = base_db::all_crates(db);
    let position: HashMap<_, usize> = all
        .iter()
        .enumerate()
        .map(|(index, krate)| (*krate, index))
        .collect();

    // Build scripts' output, which `include!` reads, belongs with the crate that includes it.
    let mut out_dirs: Vec<(String, FileId)> = Vec::new();
    for krate in all.iter() {
        if let Some(out_dir) = krate.env(db).get("OUT_DIR") {
            out_dirs.push((format!("{out_dir}/"), krate.data(db).root_file_id));
        }
    }
    // Only files some crate's module tree reaches, under its cfgs: no tests, examples, benches or other
    // platforms' modules.
    let mut used = BTreeSet::new();
    for krate in hir::Crate::all(db) {
        for module in krate.modules(db) {
            used.insert(
                module
                    .definition_source_file_id(db)
                    .original_file(db)
                    .file_id(db),
            );
        }
    }

    let root_of = |file: FileId| db.file_source_root(file).source_root_id(db);
    let mut packs: BTreeMap<u32, Pack> = BTreeMap::new();
    let mut pack_of_root: BTreeMap<u32, usize> = BTreeMap::new();
    for (file, path) in vfs.iter() {
        let host = path.to_string();
        if !host.ends_with(".rs") {
            continue;
        }
        let out_dir_owner = out_dirs
            .iter()
            .find(|(dir, _)| host.starts_with(dir.as_str()));
        if !used.contains(&file) && out_dir_owner.is_none() {
            continue;
        }
        let root = match out_dir_owner {
            Some((_, owner)) => root_of(*owner),
            None => root_of(file),
        };
        // The project's own files come from the editor.
        if !db.source_root(root).source_root(db).is_library {
            continue;
        }
        let text = db.file_text(file).text(db).to_string();
        packs
            .entry(root.0)
            .or_insert_with(|| Pack { files: Vec::new() })
            .files
            .push(File {
                path: paths.virtualize(&host),
                text,
            });
    }
    for (index, root) in packs.keys().enumerate() {
        pack_of_root.insert(*root, index);
    }

    let mut data_layout = None;
    let crates = all
        .iter()
        .map(|krate| {
            let data = krate.data(db);
            let extra = krate.extra_data(db);
            if data_layout.is_none()
                && let Ok(target) = &krate.workspace_data(db).target
            {
                data_layout = Some(target.data_layout.to_string());
            }
            let root_path = vfs.file_path(data.root_file_id).to_string();
            let origin = match &data.origin {
                CrateOrigin::Local { .. } => Origin::Local,
                CrateOrigin::Library { name, .. } | CrateOrigin::Rustc { name } => {
                    Origin::Library(name.as_str().to_owned())
                }
                CrateOrigin::Lang(lang) => Origin::Lang(lang.to_string()),
            };
            let mut cfg = cfg_list(krate.cfg_options(db));
            // The project is analysed as `cargo test` builds it, so `#[cfg(test)]` code is too.
            if origin == Origin::Local {
                cfg.push(("test".to_owned(), None));
            }
            Crate {
                root: paths.virtualize(&root_path),
                pack: pack_of_root.get(&root_of(data.root_file_id).0).copied(),
                edition: data.edition.to_string(),
                name: extra
                    .display_name
                    .as_ref()
                    .map(|name| name.canonical_name().as_str().to_owned()),
                version: extra.version.clone(),
                origin,
                cfg,
                env: krate
                    .env(db)
                    .into_iter()
                    .map(|(key, value)| (key.clone(), paths.virtualize_in(value)))
                    .collect(),
                deps: data
                    .dependencies
                    .iter()
                    .map(|dep| Dep {
                        krate: position[&dep.crate_id],
                        name: dep.name.to_string(),
                        prelude: dep.is_prelude(),
                        sysroot: dep.is_sysroot(),
                    })
                    .collect(),
                kind: match data.target_kind {
                    TargetKind::Bin => Kind::Bin,
                    TargetKind::Lib {
                        is_proc_macro: false,
                    } => Kind::Lib,
                    TargetKind::Lib {
                        is_proc_macro: true,
                    } => Kind::ProcMacro,
                    _ => Kind::Other,
                },
                attrs: data
                    .crate_attrs
                    .iter()
                    .map(|attr| {
                        attr.trim_start_matches("#![")
                            .trim_end_matches(']')
                            .to_owned()
                    })
                    .collect(),
            }
        })
        .collect();
    let packs: Vec<Pack> = packs.into_values().collect();
    let graph = Graph {
        data_layout,
        crates,
        packs: packs
            .iter()
            .map(|_| PackRef {
                file: String::new(),
            })
            .collect(),
    };
    (graph, packs)
}

fn cfg_list(options: &cfg::CfgOptions) -> Vec<(String, Option<String>)> {
    let mut cfg = Vec::new();
    let mut seen = BTreeSet::new();
    for key in options.get_cfg_keys() {
        if !seen.insert(key.as_str().to_owned()) {
            continue;
        }
        let values: Vec<_> = options.get_cfg_values(key.as_str()).collect();
        if values.is_empty() {
            cfg.push((key.as_str().to_owned(), None));
        }
        for value in values {
            cfg.push((key.as_str().to_owned(), Some(value.as_str().to_owned())));
        }
    }
    cfg
}

/// A readable name for a pack: the crate rooted in it.
fn pack_name(graph: &Graph, index: usize) -> String {
    let name = graph
        .crates
        .iter()
        .find(|krate| krate.pack == Some(index))
        .and_then(|krate| krate.name.clone())
        .unwrap_or_else(|| format!("root{index}"));
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Writes `bytes` as `<stem>-<hash>.<extension>`, returning the file name.
fn write_hashed(out: &Path, stem: &str, extension: &str, bytes: &[u8]) -> String {
    // FNV-1a: stable across builds and machines, unlike std's hasher. It names files; it isn't security.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    let name = format!("{stem}-{hash:016x}.{extension}");
    std::fs::write(out.join(&name), bytes).unwrap();
    name
}

/// Turns the build machine's paths into stable virtual ones, so none ship and packs don't depend on where
/// they were built: the project is `/playground`, the standard library `/rustlib`, crates.io crates
/// `/registry`.
struct Paths {
    prefixes: Vec<(String, String)>,
}

impl Paths {
    fn new(project: &Path) -> Self {
        let sysroot = std::process::Command::new("rustc")
            .args(["--print", "sysroot"])
            .output()
            .expect("rustc runs");
        let sysroot = String::from_utf8(sysroot.stdout).unwrap().trim().to_owned();
        let cargo_home = std::env::var("CARGO_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from(std::env::var("HOME").unwrap()).join(".cargo"));
        let mut prefixes = vec![
            (
                format!("{sysroot}/lib/rustlib/src/rust"),
                "/rustlib".to_owned(),
            ),
            (project.display().to_string(), PROJECT_ROOT.to_owned()),
        ];
        // crates.io's sources live under registry/src/<index>/.
        if let Ok(indexes) = std::fs::read_dir(cargo_home.join("registry/src")) {
            for index in indexes.flatten() {
                prefixes.push((index.path().display().to_string(), "/registry".to_owned()));
            }
        }
        Self { prefixes }
    }

    fn virtualize(&self, path: &str) -> String {
        self.prefixes
            .iter()
            .find_map(|(host, virtual_root)| {
                path.strip_prefix(host.as_str())
                    .map(|rest| format!("{virtual_root}{rest}"))
            })
            .unwrap_or_else(|| {
                panic!("{path} is outside the project, the sysroot and the registry")
            })
    }

    /// Every host path inside `text` (an environment variable's value, say), virtualized.
    fn virtualize_in(&self, text: &str) -> String {
        self.prefixes
            .iter()
            .fold(text.to_owned(), |text, (host, virtual_root)| {
                text.replace(host.as_str(), virtual_root)
            })
    }
}
