//! What the browser downloads: the crate graph of the sandbox's project (`Graph`), and the sources of
//! each library source root (`Pack`). `extract` writes them from a real Cargo load; `World::build` turns
//! the ones a project needs back into rust-analyzer's database.

use std::collections::BTreeSet;

use base_db::{
    CrateDisplayName, CrateGraphBuilder, CrateName, CrateOrigin, CrateWorkspaceData,
    DependencyBuilder, Env, LangCrateOrigin, ProcMacroLoadingError, SourceRoot, TargetKind,
};
use cfg::CfgOptions;
use hir::ProcMacrosBuilder;
use ide::AnalysisHost;
use ide_db::ChangeWithProcMacros;
use intern::Symbol;
use paths::AbsPathBuf;
use serde::{Deserialize, Serialize};
use span::Edition;
use triomphe::Arc;
use vfs::{FileId, VfsPath, file_set::FileSet};

/// Where the project lives in the virtual file system; its files are `/playground/src/...`.
pub const PROJECT_ROOT: &str = "/playground";

#[derive(Serialize, Deserialize)]
pub struct Graph {
    /// The target's data layout, which rust-analyzer needs for layout-dependent analysis.
    pub data_layout: Option<String>,
    pub crates: Vec<Crate>,
    pub packs: Vec<PackRef>,
}

/// A library source root's file, named by its content so browsers can cache it forever.
#[derive(Serialize, Deserialize)]
pub struct PackRef {
    pub file: String,
}

#[derive(Serialize, Deserialize)]
pub struct Pack {
    pub files: Vec<File>,
}

#[derive(Serialize, Deserialize)]
pub struct File {
    pub path: String,
    pub text: String,
}

#[derive(Serialize, Deserialize)]
pub struct Crate {
    /// Its root module's virtual path.
    pub root: String,
    /// The pack holding its sources; `None` for the project's own crate, whose files come from the editor.
    pub pack: Option<usize>,
    pub edition: String,
    pub name: Option<String>,
    pub version: Option<String>,
    pub origin: Origin,
    /// Atoms (`unix`) and key-value pairs (`target_os = "linux"`).
    pub cfg: Vec<(String, Option<String>)>,
    pub env: Vec<(String, String)>,
    pub deps: Vec<Dep>,
    pub kind: Kind,
    /// Crate attributes without their `#![...]`.
    pub attrs: Vec<String>,
}

#[derive(Serialize, Deserialize)]
pub struct Dep {
    pub krate: usize,
    pub name: String,
    pub prelude: bool,
    pub sysroot: bool,
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
pub enum Origin {
    Local,
    Library(String),
    Lang(String),
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
pub enum Kind {
    Bin,
    Lib,
    ProcMacro,
    Other,
}

impl Graph {
    /// The project's own crate.
    pub fn local(&self) -> usize {
        self.crates
            .iter()
            .position(|krate| krate.origin == Origin::Local && krate.kind == Kind::Bin)
            .expect("the graph has the project's crate")
    }

    /// The crates a project needs: its own, the sysroot, and those of `dependencies` (names as in
    /// `Cargo.toml`) that the sandbox has, each with what it depends on.
    pub fn needed(&self, dependencies: &[String]) -> BTreeSet<usize> {
        let local = self.local();
        let wanted = |dep: &Dep| {
            dep.sysroot
                || dependencies
                    .iter()
                    .any(|name| name.replace('-', "_") == dep.name)
        };
        let mut needed = BTreeSet::new();
        let mut stack: Vec<usize> = self.crates[local]
            .deps
            .iter()
            .filter(|dep| wanted(dep))
            .map(|dep| dep.krate)
            .collect();
        needed.insert(local);
        while let Some(krate) = stack.pop() {
            // A proc macro's own dependencies (syn, quote) only matter for running it, which the browser
            // can't do; the macro crate itself stays, so its derives resolve (to "expansion disabled").
            if needed.insert(krate) && self.crates[krate].kind != Kind::ProcMacro {
                stack.extend(self.crates[krate].deps.iter().map(|dep| dep.krate));
            }
        }
        needed
    }

    /// The packs those crates' sources are in.
    pub fn packs_for(&self, crates: &BTreeSet<usize>) -> BTreeSet<usize> {
        crates
            .iter()
            .filter_map(|&krate| self.crates[krate].pack)
            .collect()
    }
}

/// rust-analyzer's database over the packs a project needs, and the project's own (local) files.
pub struct World {
    pub host: AnalysisHost,
    /// Every file's virtual path, by `FileId`.
    pub paths: Vec<String>,
    /// The project's source root: its id, and its files.
    pub local_root: base_db::SourceRootId,
    pub local_files: FileSet,
    /// The project crate's root module, `src/main.rs`.
    pub main: FileId,
}

impl World {
    /// `packs` holds a `Pack` for each index of `graph.packs_for(crates)`, in that order.
    pub fn build(graph: &Graph, crates: &BTreeSet<usize>, packs: Vec<(usize, Pack)>) -> World {
        let mut change = ChangeWithProcMacros::default();
        let mut paths = Vec::new();
        let mut roots = Vec::new();
        let mut texts = Vec::new();
        let mut pack_roots = std::collections::HashMap::new();
        for (index, pack) in packs {
            let mut set = FileSet::default();
            for file in pack.files {
                let id = FileId::from_raw(paths.len() as u32);
                set.insert(id, VfsPath::new_virtual_path(file.path.clone()));
                paths.push(file.path);
                texts.push((id, file.text));
            }
            pack_roots.insert(index, roots.len());
            roots.push(SourceRoot::new_library(set));
        }

        // The project's root module exists from the start: the crate graph needs it. The editor fills it in.
        let local_root = base_db::SourceRootId(roots.len() as u32);
        let main_path = format!("{PROJECT_ROOT}/src/main.rs");
        let main = FileId::from_raw(paths.len() as u32);
        let mut local_files = FileSet::default();
        local_files.insert(main, VfsPath::new_virtual_path(main_path.clone()));
        paths.push(main_path);
        texts.push((main, String::new()));
        roots.push(SourceRoot::new_local(local_files.clone()));
        change.set_roots(roots);

        let workspace = Arc::new(CrateWorkspaceData {
            target: match &graph.data_layout {
                Some(layout) => Ok(base_db::target::TargetData {
                    data_layout: layout.clone().into_boxed_str(),
                    arch: base_db::target::Arch::Other,
                }),
                None => Err("no data layout".into()),
            },
            toolchain: None,
        });
        // Only proc-macro expansion reads it, and there is none in the browser.
        let cwd = Arc::new(AbsPathBuf::assert(PROJECT_ROOT.into()));
        let by_path: std::collections::HashMap<&str, FileId> = paths
            .iter()
            .enumerate()
            .map(|(index, path)| (path.as_str(), FileId::from_raw(index as u32)))
            .collect();
        let file_of = |path: &str| {
            *by_path
                .get(path)
                .unwrap_or_else(|| panic!("no file {path}"))
        };

        let mut builder = CrateGraphBuilder::default();
        let mut proc_macros = ProcMacrosBuilder::default();
        let mut ids = std::collections::HashMap::new();
        for &index in crates {
            let krate = &graph.crates[index];
            let id = builder.add_crate_root(
                file_of(&krate.root),
                edition(&krate.edition),
                krate
                    .name
                    .as_deref()
                    .map(CrateDisplayName::from_canonical_name),
                krate.version.clone(),
                cfg_options(&krate.cfg),
                None,
                krate.env.iter().cloned().collect::<Env>(),
                match &krate.origin {
                    Origin::Local => CrateOrigin::Local {
                        repo: None,
                        name: krate.name.as_deref().map(Symbol::intern),
                    },
                    Origin::Library(name) => CrateOrigin::Library {
                        repo: None,
                        name: Symbol::intern(name),
                    },
                    Origin::Lang(name) => CrateOrigin::Lang(LangCrateOrigin::from(name.as_str())),
                },
                krate.attrs.clone(),
                match krate.kind {
                    Kind::Bin => TargetKind::Bin,
                    Kind::Lib => TargetKind::Lib {
                        is_proc_macro: false,
                    },
                    Kind::ProcMacro => TargetKind::Lib {
                        is_proc_macro: true,
                    },
                    Kind::Other => TargetKind::Other,
                },
                cwd.clone(),
                workspace.clone(),
            );
            // No proc-macro server in the browser: say so, as rust-analyzer does when they're turned off.
            if krate.kind == Kind::ProcMacro {
                proc_macros.insert(id, Err(ProcMacroLoadingError::Disabled));
            }
            ids.insert(index, id);
        }
        for &index in crates {
            for dep in &graph.crates[index].deps {
                // A dependency the project didn't ask for (only the project's own crate has those).
                let Some(&target) = ids.get(&dep.krate) else {
                    continue;
                };
                builder
                    .add_dep(
                        ids[&index],
                        DependencyBuilder::with_prelude(
                            CrateName::normalize_dashes(&dep.name),
                            target,
                            dep.prelude,
                            dep.sysroot,
                        ),
                    )
                    .expect("cargo's graph is acyclic");
            }
        }
        change.set_proc_macros(proc_macros);
        change.set_crate_graph(builder);
        for (id, text) in texts {
            change.change_file(id, Some(text));
        }

        let mut host = AnalysisHost::default();
        // Not `AnalysisHost::apply_change`, which times itself: there's no clock on wasm32-unknown-unknown.
        change.apply(host.raw_database_mut());
        World {
            host,
            paths,
            local_root,
            local_files,
            main,
        }
    }
}

fn edition(text: &str) -> Edition {
    match text {
        "2015" => Edition::Edition2015,
        "2018" => Edition::Edition2018,
        "2021" => Edition::Edition2021,
        _ => Edition::Edition2024,
    }
}

fn cfg_options(cfg: &[(String, Option<String>)]) -> CfgOptions {
    let mut options = CfgOptions::default();
    for (key, value) in cfg {
        match value {
            Some(value) => options.insert_key_value(Symbol::intern(key), Symbol::intern(value)),
            None => options.insert_atom(Symbol::intern(key)),
        }
    }
    options
}
