# Git-clean regressions on the real corpus (issue #86)

`lockmerge-bench check --fixtures tests/fixtures` on main (commit 0c7d22812, release build): 23 regressions of 32 git-clean-correct cases, 0 false merges, 0 errors. The v1 target (ADR 0017) allows 5%, so at most 1 of 32.

## Grouped by the set of blocking codes

| Codes | Cases |
| --- | --- |
| R14, R15, R6 | 3: nushell-nushell/51e48bee53ba, nushell-nushell/698f768a0653, nushell-nushell/7b2116dc290f |
| R14, R6 | 3: nushell-nushell/41366f6cc445, nushell-nushell/77fc10a6825b, rust-lang-cargo/bcbd58b238be |
| DOWNGRADE, FEATURES, R14, R15, R6, UNPROVEN | 2: biomejs-biome/2ebfdd395d44, biomejs-biome/91116aca3d7a |
| FEATURES, R14, R6 | 2: astral-sh-ruff/eaaa156f71cf, sharkdp-bat/d295b3a39435 |
| DOWNGRADE, FEATURES, R14, R15, R5 | 1: zellij-org-zellij/f0bc2977434d |
| DOWNGRADE, FEATURES, R14, R15, R5, R6, UNPROVEN | 1: biomejs-biome/0ef539454148 |
| DOWNGRADE, R14 | 1: biomejs-biome/846b3ba47cf6 |
| DOWNGRADE, R14, R6 | 1: biomejs-biome/b19bc70f4eab |
| FEATURES | 1: nushell-nushell/dfd321a679ff |
| FEATURES, R14 | 1: astral-sh-ruff/a1e5cca01017 |
| FEATURES, R14, R15, R5 | 1: zellij-org-zellij/be692fd6b01e |
| FEATURES, R14, R15, R5, R6, UNPROVEN | 1: tauri-apps-tauri/25e783370136 |
| R12, R15, R6 | 1: lapce-lapce/354a23c47085 |
| R14 | 1: nushell-nushell/5ed783164d8d |
| R14, R15 | 1: tauri-apps-tauri/1efa5e718400 |
| R15 | 1: rust-lang-cargo/80faef77cb26 |
| R6 | 1: lapce-lapce/849ac6753fe9 |

A code names many different causes, so the groups by code are small and mixed. The causes behind them, which the proposals follow:

- A manifest that only one side has (a new workspace crate), or that is not saved for the case: R14, R6.
- Selection comparisons of ADRs 0016, 0020 and 0030 (a new declaration that selects, a changed declaration, `[features]` or `members`, a dependency the other branch changed): FEATURES, R6.
- A path crate moved to a release that depends on other targets, or dropped: R14, R5.
- `links` of a package that is not from a registry: R15.
- A manifest text conflict that is not two insertions: R14, R6.

## Proposals

| ADR | Rule | Cases it takes part in resolving |
| --- | --- | --- |
| 0033 | Read an inherited `default-features` | nushell 5ed783164d8d (alone); part of nushell 77fc10a6825b |
| 0034 | Let the merged manifests give a path package's `links` | rust-lang-cargo 80faef77cb26 (alone) |
| 0035 | Leave dev-dependency edges out of the cycle check | part of nushell 77fc10a6825b |
| 0036 | Read `[patch]` and repeated declarations in M2 | part of nushell 77fc10a6825b |
| 0037 | Accept a new workspace crate that cannot interact | nushell 7b2116dc290f |

## Projected count

**19 regressions of 32 (59%) if all five were accepted**, down from 23. This does not reach the 5% target.

Treat this as the best case. It was measured with throwaway code, since reverted, that was looser than the proposed conditions: it did not check all the neighbors each ADR keeps refused. A run of that code over all 23 regression cases without the new-crate part resolved three; a run with it over the six cases it could matter to resolved the fourth. No false merge appeared, which proves nothing about the rules.

## No rule proposed

- **Changed selections** (most FEATURES refusals). Accepting them means computing Cargo's feature resolution from the index, which ADR 0030 rejected because a mistake writes a wrong lockfile. With the comparisons switched off more cases passed, but that is not sound. No narrower sound rule was found.
- **Git packages' `links`** (for example lapce 849ac6753fe9 and biome 91116aca3d7a). The git manifest at the locked commit is not an input.
- **Manifest text conflicts that change base lines.** A three-way merge of single `key = value` lines looks sound where each key changed on one side only (it would amend ADR 0019). It was not seen to resolve a case, so it is left as a follow-up.
- **Downgrades** (ADR 0008 rule D). A lower version can lack a feature the other side enables. An index-based proof may be possible; no case was shown to be resolved by it.
- **Workspace path dependencies no member inherits.** lockmerge reads them and refuses when the manifest is absent; Cargo likely does not. Some biome refusals name such a manifest (`crates/biome_bench_utils`), which may also be a gap in the saved case. Neither was verified.
- **Dependencies changed by the other branch** (ruff a1e5cca01017). Skipping that check led on to R4 and UNWRITABLE, so a rule would need more than that one relaxation.

## Every refusal, per case

From the diagnosis section, with package sources shortened. R15 names the first package it could not read. Refusals with the same code and cause share a line. "Partial" means the diagnosis says some checks did not run, so the list may be incomplete.

### astral-sh-ruff/a1e5cca01017 (partial)

- FEATURES: schemars_derive (the other branch changed the dependencies of the old version)
- R14: arc-swap, libc, schemars, syn (dependency ruff_db inherits from the workspace and has other keys)

### astral-sh-ruff/eaaa156f71cf (partial)

- FEATURES: tracing-subscriber 0.3.23 (a dependency that the unchanged branch still has is dropped)
- R14: arc-swap, libc, schemars, schemars_derive, syn (dependency ruff_db inherits from the workspace and has other keys)
- R6: ruff_db 0.0.22, ruff_server 0.0.22, ty_server 0.0.0 (dependency ruff_db inherits from the workspace and has other keys)

### biomejs-biome/0ef539454148 (partial)

- DOWNGRADE: cc [branch: ours; from: 1.4.1; to: 1.4.0], find-msvc-tools [branch: ours; from: 0.1.10; to: 0.1.9]
- FEATURES: biome_analyze, biome_plugin_loader (the other branch changed the dependencies of the old version)
- R14: biome_analyze_macros, biome_css_analyze, biome_css_formatter, biome_css_parser, biome_css_semantic, biome_css_syntax, biome_db, biome_deserialize, biome_diagnostics, biome_formatter, biome_fs, biome_graphql_analyze, biome_graphql_formatter, biome_grit_formatter, biome_grit_parser, biome_grit_patterns, biome_html_formatter, biome_html_parser, biome_html_syntax, biome_js_formatter, biome_js_parser, biome_js_runtime, biome_js_semantic, biome_js_syntax, biome_js_transform, biome_js_type_info, biome_json_analyze, biome_json_formatter, biome_languages, biome_markdown_formatter, biome_module_graph, biome_package, biome_project_layout, biome_resolver, biome_rule_options, biome_tailwind_parser, biome_yaml_formatter (the new version depends on other targets)
- R14: clap, clap_builder, libmimalloc-sys, log, pkg-config, biome_aria, biome_aria_metadata, biome_console, biome_control_flow, biome_css_factory, biome_deserialize_macros, biome_diagnostics_categories, biome_diagnostics_macros, biome_glob, biome_graphql_factory, biome_graphql_parser, biome_graphql_semantic, biome_graphql_syntax, biome_grit_factory, biome_grit_syntax, biome_html_factory, biome_js_factory, biome_js_type_info_macros, biome_jsdoc_comment, biome_json_factory, biome_json_parser, biome_json_syntax, biome_json_value, biome_line_index, biome_lsp_converters, biome_markdown_factory, biome_markdown_parser, biome_markdown_syntax, biome_markup, biome_module_replacements, biome_parser, biome_rowan, biome_string_case, biome_suppression, biome_tailwind_factory, biome_tailwind_syntax, biome_text_edit, biome_text_size, biome_unicode_table, biome_yaml_factory, biome_yaml_parser, biome_yaml_syntax, bpaf, camino, cfg-if, salsa, salsa-macro-rules, salsa-macros, smallvec, uuid, biome_test_utils 0.0.0 (the text merge of Cargo.toml conflicts: a conflict hunk changes lines of the base; only insertions are read)
- R15: biome_manifest 0.0.1 (not a registry package, so its `links` cannot be read from the index)
- R5: biome_analyze 0.5.7, biome_plugin_loader 0.0.1 (a path package cannot be dropped)
- R6: biome_cli 0.0.0, biome_ruledoc_utils 0.0.1, rules_check 0.0.0, xtask_codegen 0.0.0 (the text merge of Cargo.toml conflicts: a conflict hunk changes lines of the base; only insertions are read)
- R6: biome_configuration 0.0.1, biome_configuration_macros 0.0.1, biome_js_analyze 0.5.7, biome_service 0.0.0 (the combined edges make a dependency cycle)
- UNPROVEN: codspeed-divan-compat-walltime 5.0.1, ring 0.17.13 (present in all three, and no rule proves the merged entry)

### biomejs-biome/2ebfdd395d44 (partial)

- DOWNGRADE: cc [branch: ours; from: 1.4.1; to: 1.4.0], find-msvc-tools [branch: ours; from: 0.1.10; to: 0.1.9]
- FEATURES: libmimalloc-sys (the other branch changed the dependencies of the old version)
- R14: clap, clap_builder, log, pkg-config, xtask_codegen 0.0.0, libc, xtask_coverage 0.0.0 (crates/biome_yaml_analyze/Cargo.toml: `crates/biome_yaml_analyze/Cargo.toml` is not saved on all three sides)
- R15: biome_manifest 0.0.1 (not a registry package, so its `links` cannot be read from the index)
- R6: biome_cli 0.0.0 (crates/biome_yaml_analyze/Cargo.toml: `crates/biome_yaml_analyze/Cargo.toml` is not saved on all three sides)
- R6: biome_plugin_loader 0.7.0 (the combined edges make a dependency cycle)
- UNPROVEN: codspeed 5.0.1, codspeed-divan-compat-walltime 5.0.1, git2 0.21.0, libgit2-sys 0.18.5+1.9.4, libz-sys 1.1.8, mio 1.2.0, notify 8.2.0, openssl-sys 0.9.117, ring 0.17.13, tikv-jemalloc-sys 0.6.1+5.3.0-1-ge13ca993e8ccb9ba9847cc330696e02839f328f7 (present in all three, and no rule proves the merged entry)

### biomejs-biome/846b3ba47cf6 (partial)

- DOWNGRADE: cc [branch: ours; from: 1.4.1; to: 1.4.0], find-msvc-tools [branch: ours; from: 0.1.10; to: 0.1.9]
- R14: spin (several versions of the crate changed)
- R14: futures-buffered 0.2.12 (a target changed without a version move; the retargeted package is not the same package in all three lockfiles)
- R14: libmimalloc-sys, biome_js_analyze 0.5.7, h2, biome_markdown_parser 0.0.1 (crates/biome_bench_utils/Cargo.toml: `crates/biome_bench_utils/Cargo.toml` is not saved on all three sides)

### biomejs-biome/91116aca3d7a (partial)

- DOWNGRADE: cc [branch: ours; from: 1.4.1; to: 1.4.0], find-msvc-tools [branch: ours; from: 0.1.10; to: 0.1.9]
- FEATURES: deranged, icu_provider, regress (the new version lacks a dependency its index entry still lists)
- R14: hashbrown, intrusive-collections (several versions of the crate changed)
- R14: biome_react_compiler 0.0.0 (a target changed without a version move; the retargeted package is not a registry package)
- FEATURES: hashbrown 0.15.5, wit-bindgen 0.51.0 (a dependency that the unchanged branch still has is dropped)
- R14: hashlink 0.12.0, salsa 0.27.2 (a target changed without a version move; the retargeted package is not the same package in all three lockfiles)
- R14: libmimalloc-sys, biome_configuration 0.0.1, arrayvec, bitflags, boa_ast, boa_engine, boa_gc, boa_interner, boa_macros, boa_parser, boa_string, bytemuck, crossbeam, dashmap, fast-float2, float16, futures-concurrency, getrandom, icu_collections, icu_locale_core, icu_normalizer, icu_normalizer_data, icu_properties, icu_properties_data, indexmap, itoa, jiff, jiff-static, num-bigint, num-conv, num-integer, num_enum, num_enum_derive, portable-atomic, proc-macro-error-attr3, proc-macro-error3, rand, rustc_version, rustls, rustls-webpki, ryu-js, syn, thin-vec, thiserror, thiserror-impl, time, time-core, time-macros, tinystr, ureq, ureq-proto, writeable, yoke, yoke-derive, zerofrom, zerofrom-derive, zerotrie, zerovec, zerovec-derive, biome_string_case 0.5.7 (crates/biome_manifest/Cargo.toml: `crates/biome_manifest/Cargo.toml` is not saved on all three sides)
- R15: biome_manifest 0.0.1 (not a registry package, so its `links` cannot be read from the index)
- R6: biome_analyze 0.5.7, biome_js_analyze 0.5.7, biome_plugin_loader 0.0.1, biome_service 0.0.0 (the combined edges make a dependency cycle)
- UNPROVEN: codspeed 5.0.1 (present in all three, and no rule proves the merged entry)
- R6: xtask_codegen 0.0.0 (crates/biome_manifest/Cargo.toml: `crates/biome_manifest/Cargo.toml` is not saved on all three sides)

### biomejs-biome/b19bc70f4eab (partial)

- DOWNGRADE: cc [branch: ours; from: 1.4.1; to: 1.4.0], find-msvc-tools [branch: ours; from: 0.1.10; to: 0.1.9]
- R14: libmimalloc-sys, biome_configuration 0.0.1, defmt, defmt-macros, getrandom, papaya, uuid, xtask_coverage 0.0.0 (crates/biome_bench_utils/Cargo.toml: `crates/biome_bench_utils/Cargo.toml` is not saved on all three sides)
- R6: biome_js_analyze 0.5.7 (the combined edges make a dependency cycle)

### lapce-lapce/354a23c47085 (partial)

- R12: tracing-attributes 0.2.0 (no path package depends on it, so no manifest declares the source of tracing-attributes 0.2.0)
- R12: tracing-core 0.2.0 (the old and the new id are not the only ones of the crate the branch changed)
- R15: lsp-types 0.95.1 (not a registry package, so its `links` cannot be read from the index)
- R6: lapce-app 0.3.1, lapce-proxy 0.3.1 (the [patch] of the merged manifest differs from the one in theirs's)

### lapce-lapce/849ac6753fe9

- R6: lapce-app 0.3.1 (a git package is not the kind of dependency the manifest declares)

### nushell-nushell/41366f6cc445

- R14: nu-engine 0.1.0 (crates/nu-term-grid/Cargo.toml: `crates/nu-term-grid/Cargo.toml` is not saved on all three sides)
- R6: nu-command 0.1.0 (crates/nu-term-grid/Cargo.toml: `crates/nu-term-grid/Cargo.toml` is not saved on all three sides)

### nushell-nushell/51e48bee53ba (partial)

- R14: backtrace, byte-unit, instant, libc, mio, object, ppv-lite86, termtree, nu-protocol 0.1.0 (crates/nu-plugin/Cargo.toml: `crates/nu-plugin/Cargo.toml` is not saved on all three sides)
- R15: nu-plugin 0.1.0 (not a registry package, so its `links` cannot be read from the index)
- R6: nu-command 0.1.0 (crates/nu-plugin/Cargo.toml: `crates/nu-plugin/Cargo.toml` is not saved on all three sides)

### nushell-nushell/5ed783164d8d (partial)

- R14: data-encoding, shadow-rs, lru (dependency rstest inherits from the workspace and has other keys)

### nushell-nushell/698f768a0653 (partial)

- R14: nu-command 0.1.0, reedline (the text merge of crates/nu-command/Cargo.toml conflicts: a conflict hunk changes lines of the base; only insertions are read)
- R15: nu-term-grid 0.36.0 (not a registry package, so its `links` cannot be read from the index)
- R6: engine-q 0.1.0 (the text merge of crates/nu-command/Cargo.toml conflicts: a conflict hunk changes lines of the base; only insertions are read)

### nushell-nushell/77fc10a6825b (partial)

- R14: data-encoding, lru, shadow-rs, fancy-regex (dependency rstest inherits from the workspace and has other keys)
- R6: nu-command 0.112.3, nu-protocol 0.112.3 (the combined edges make a dependency cycle)

### nushell-nushell/7b2116dc290f

- R14: nu-parser 0.1.0 (crates/nu-plugin/Cargo.toml: `crates/nu-plugin/Cargo.toml` is not saved on all three sides)
- R15: nu-plugin 0.1.0 (not a registry package, so its `links` cannot be read from the index)
- R6: nu-command 0.1.0 (crates/nu-plugin/Cargo.toml: `crates/nu-plugin/Cargo.toml` is not saved on all three sides)

### nushell-nushell/dfd321a679ff (partial)

- FEATURES: reedline, miette, miette-derive, smallvec, supports-color, supports-unicode (the declaration of nu-path in crates/nu-command/Cargo.toml is new and selects)

### rust-lang-cargo/80faef77cb26

- R15: cargo-credential-macos-keychain 0.4.28 (not a registry package, so its `links` cannot be read from the index)

### rust-lang-cargo/bcbd58b238be (partial)

- R14: cargo-credential, cargo-util-schemas (the new version depends on other targets)
- R14: cargo 0.103.0 (a target changed without a version move; the retargeted package is not a registry package)
- R6: cargo-util-config 0.1.0 (the combined manifests are not proven to select what theirs was resolved with: the declaration of jiff in credential/cargo-credential/Cargo.toml is new and selects)

### sharkdp-bat/d295b3a39435 (partial)

- R14: errno (several versions of the crate changed)
- R14: rustix 0.37.3 (a target changed without a version move; the retargeted package is not the same package in all three lockfiles)
- FEATURES: expect-test (Cargo.toml: the [features] table differs)
- R6: bat 0.23.0 (the combined manifests are not proven to select what theirs was resolved with: Cargo.toml: the [features] table differs)

### tauri-apps-tauri/1efa5e718400 (partial)

- R14: muda, tao, tray-icon (examples/resources/src-tauri/Cargo.toml: `examples/resources/src-tauri/Cargo.toml` is not saved on all three sides)
- R15: resources 0.1.0 (not a registry package, so its `links` cannot be read from the index)

### tauri-apps-tauri/25e783370136 (partial)

- FEATURES: jsonrpsee-client-transport, jsonrpsee-core, jsonrpsee-server, jsonrpsee-types, tauri, tauri-bundler, tauri-codegen, tauri-runtime, tauri-utils, tray-icon (the other branch changed the dependencies of the old version)
- R14: tauri-cli (the new version depends on other targets)
- FEATURES: tar, thiserror-impl (the declaration of objc2-app-kit in crates/tauri-runtime-wry/Cargo.toml differs)
- FEATURES: thiserror (a dependent exists only on the other branch)
- R15: tauri 2.0.0-rc.16 (not a registry package, so its `links` cannot be read from the index)
- R5: tauri 2.0.0-rc.15, tauri-bundler 2.0.1-rc.13, tauri-codegen 2.0.0-rc.12, tauri-runtime 2.0.0-rc.12, tauri-utils 2.0.0-rc.12 (a path package cannot be dropped)
- UNPROVEN: tauri-plugin-log 2.0.0-rc.2 (present in all three, and no rule proves the merged entry)
- R6: tauri-plugin-sample 0.1.0 (the combined manifests are not proven to select what theirs was resolved with: the declaration of objc2-app-kit in crates/tauri-runtime-wry/Cargo.toml differs)

### zellij-org-zellij/be692fd6b01e (partial)

- FEATURES: zellij (the other branch changed the dependencies of the old version)
- R14: zellij-utils (the new version depends on other targets)
- R15: zellij 0.21.0 (not a registry package, so its `links` cannot be read from the index)
- R5: zellij 0.20.0 (a path package cannot be dropped)

### zellij-org-zellij/f0bc2977434d (partial)

- DOWNGRADE: wasi [branch: ours; from: 0.10.2+wasi-snapshot-preview1; to: 0.10.0+wasi-snapshot-preview1]
- FEATURES: zellij, zellij-client, zellij-server, zellij-utils (the other branch changed the dependencies of the old version)
- R14: async-io, atty, cc, darling, darling_core, darling_macro, enumset, enumset_derive, erased-serde, hashbrown, hermit-abi, indexmap, instant, libc, mio, object, once_cell, openssl-sys, pin-project-lite, polling, rand, rand_chacha, rand_core, rand_hc, redox_syscall, rustc-demangle, structopt, structopt-derive, syn, thiserror, thiserror-impl, time, unicode-segmentation, vcpkg, wast, wat, log 0.4.14, zellij-tile, zellij-tile-utils (the text merge of Cargo.toml conflicts: a conflict hunk changes lines of the base; only insertions are read)
- R15: zellij 0.16.0 (not a registry package, so its `links` cannot be read from the index)
- R5: zellij 0.15.0, zellij-client 0.15.0, zellij-server 0.15.0, zellij-utils 0.15.0 (a path package cannot be dropped)

## Option B measured (issue #150)

Option B of #140: the driver accepts git's clean text merge of `Cargo.lock` when lockmerge refuses. `lockmerge-bench check` now reports it for both corpora (diagnosis only). `lockmerge check` does not exist yet, so the report models its R5 and R6 refusals (`crates/lockmerge-bench/src/option_b.rs`).

**Real corpus.** lockmerge refuses 24 cases where `git merge` is clean: 22 git-clean-correct and 2 git-clean-wrong. The agent corpus has none.

| Policy | Regressions of 32 | False merges |
| --- | --- | --- |
| Refuse (today) | 22 | 0 |
| B, no veto | 0 | 2 |
| B, veto by L0 and L1 | 0 | 0 |
| B, veto by L0, L1, parse, R5 and R6 | 0 | 0 |

**The two wrong cases** (rust-lang-rust-analyzer 2e2e3ebec912 and 3099a7f4d6c4) are byte for byte `expected`. This is a benchmark bug. `la-arena` 0.3.1 is in both lockfiles twice, as a path package and from crates.io. The oracle does not verify how Cargo writes edges to such a pair, so L0 fails, and `judge` (`classify.rs`) calls a result wrong on an L0 failure before it compares it with `expected`. `expected` itself fails the same check. The bug is not fixed here. lockmerge's parser refuses the same form (`CANON`), and `cargo metadata --locked` accepts both results on stubbed trees.

Read with those two as correct (34 git-clean-correct), there are no false merges under any policy. Today's refusals make 24 regressions, B with no veto or with L0 and L1 (once the oracle accepts them) makes none, and the full veto still refuses both through `parse`, so 2.

So the corpus holds no case where git's result is actually wrong, and **it says nothing about how often the checks or the L3 audit would catch one**. With 0 wrong results in 24, the 95% upper bound on that rate is still about 12% (rule of three). These merges also come from history where a clean git result was likely committed as it was, which favors git.

**L3.** The checks miss no wrong case here, so there is no case to reason from. In general the audit (`cargo metadata --locked`) rejects a lockfile Cargo would have to change. It cannot reject one that is consistent with the merged manifests but is not what the branches intended, such as a lost version bump whose old version still meets the requirement. `lockmerge-bench audit` only audits lockfiles lockmerge writes, so it would see git's results only once the driver writes them.

**Before implementing B.** R5 did not run on 9 of the 24 results (manifests that conflict or are not saved, or a file that does not parse), so a veto built on it has gaps. `git merge-file`, which a driver would run, is clean on one case where `git merge` conflicts (rust-lang-rustfmt b596c93cc022): a driver must not assume the two agree.
