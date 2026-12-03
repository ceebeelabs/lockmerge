# 0028. Keep refusing two different declarations of one dependency (confirms ADR 0008 decision 5 and ADR 0019)

- Status: Accepted
- Date: 2026-12-03

## Context

bat-07 and fd-07 (issue #122, group 4) are refused with R6, "both branches changed the target of" `humantime` and `semver`. In both, the two branches add the same key to the same `[dependencies]` table of one package with different exact requirements:

| Case | Ours | Theirs | `expected` |
| --- | --- | --- | --- |
| bat-07 | `humantime = "=2.4.0"` | `humantime = "=2.3.0"` | 2.4.0 |
| fd-07 | `semver = "=1.0.28"` | `semver = "=1.0.27"` | 1.0.28 |

The text merge of `Cargo.toml` conflicts, and the conflict is not the shape M4 reads (ADR 0019 refuses a key that both sides insert). No version satisfies both requirements. `expected` was built by running `cargo add` twice, the higher version last, so the second command replaced the first declaration. It shows what one resolution of the manifest conflict gives, not what the two branches determine.

## Decision

We keep the refusal and add no rule. The merged manifest does not exist: whoever resolves the conflict chooses which requirement stays. A lockfile written for one choice is wrong for the other, and the driver writes only the lockfile, so it cannot settle `Cargo.toml` to match its choice.

If someone keeps theirs' `=2.3.0` after the driver wrote 2.4.0, `cargo --locked` fails. A person who sees a lockfile without conflict markers has no reason to expect that.

## Considered options

- **Take the higher version.** It matches `expected` in both cases, but only because of how the corpus was built. It guesses the manifest resolution. Rejected.
- **Extend M4 to pick one of two lines with the same key.** M4 keeps both insertions; picking one discards a branch's request. Rejected.
- **Accept when both requirements admit the higher version** (`"2.3"` and `"2.4"`): either line a person keeps is then satisfied by it. It resolves neither case, whose requirements are exact, and does not cover a third requirement written while resolving. Not proposed.
- **Keep the refusal** (this decision).

## Consequences

- bat-07 and fd-07 stay refused. They count against the 90% target of ADR 0008 decision 14: at most 30 of the 32 reachable agent-corpus conflicts can be resolved (93.75%).
- Whether such cases belong in the agent corpus as conflicts the driver should resolve is a question about the corpus, left to the owner. This ADR changes no metric.
- Two branches that declare the crate differently in manifests that merge cleanly (different members, or different tables) are not this case. ADR 0026 does not accept them either: it refuses a path package that depends on the lower version.

## References

- Issue #122; ADR 0008 decisions 5 and 14; ADR 0019; `docs/formats/cargo-lock.md` sections 4.2 and 4.5.
- `tests/fixtures/cargo-agent/sharkdp-bat/bat-07`, `tests/fixtures/cargo-agent/sharkdp-fd/fd-07`.
