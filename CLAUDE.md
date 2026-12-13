# cohost

Locally hosted AI VTuber co-host: pnpm TypeScript monorepo, services on a Redis
Streams bus. See `docs/high-level-design.md` for the system design and the docs
site under `docs/` (published at https://codercoco-studios.github.io/cohost/) for
operator and developer documentation.

## Commands

Every command is a `mise.toml` task (`mise run <task>`); toolchains come from
`mise.toml` through `mise install`. Dependency edits are `pnpm add`/`pnpm remove`
and `cargo add`/`cargo remove`, run directly.

- `mise run build` — the bus addon, `tsc -b` and the dashboard UI
- `mise run typecheck` — `tsc -b` plus the dashboard UI type check
- `mise run lint` — type check, oxlint type-aware (rules in `.oxlintrc.json`), `cargo fmt --check`, Clippy; any finding fails
- `mise run test` — build, then the Rust tests and every `test/*.test.ts` with node:test + tsx
- `mise run test:only` — skip the build
- `mise run test:file -- <file>…` — build, then the given test files

## Mintlify docs

User docs for the CoderCoco Studios docs site (https://coder-coco.mintlify.app/cohost/) live in `mintlify/` as MDX; the
parent repo `codercoco-studios/docs` aggregates that folder. Keep `mintlify/docs.json` to `$schema` and `navigation`
only: the parent supplies theme, name, colours and logo. Preview with `mise run docs:mintlify` (`bin/mint-preview.mjs`),
not plain `mint dev`, which refuses the navigation-only `docs.json`. Run `npx mint broken-links` from `mintlify/`
before committing a change there.

## Pre-alpha: no backward compatibility

cohost is pre-alpha and has never been deployed. Do not keep legacy config keys,
env vars, deprecated aliases, migration shims, or upgrade notes. When a design
changes, replace the old shape outright and update specs, tests, config
examples, compose, and docs to match.

## Stacked PRs

Work is delivered as stacks of small PRs, each based on the branch of the PR below it, with the stack registered on GitHub.
A stack's history is linear. When a branch in a stack changes, restack the branches above it by rebasing, and push them with a
lease: `git rebase --onto <new tip of the parent> <old tip of the parent> <branch>`, then
`git push --force-with-lease=<branch>:<expected old sha> origin <branch>`. Never plain `--force`. Rebasing and force-pushing with
a lease is allowed on the branches of a stack and nowhere else; another branch still takes a merge of its base, never a rewrite.
Never merge a stack's PRs; the owner does.

In a cloud session GraphQL is refused, so `gh stack` and `gh pr` do not work. Use plain git for branches and `gh api` (REST) for the
rest: `POST /repos/{owner}/{repo}/pulls` for a PR, `POST /repos/{owner}/{repo}/stacks` with `{"pull_requests":[...]}` (bottom to top)
for a new stack, and `POST /repos/{owner}/{repo}/stacks/{n}/add` to put new PRs on top of an existing one.

## Specs

Behavior is specified with linked-intent development (LID, below): the HLD at
`docs/high-level-design.md`, per-segment LLDs and EARS specs under
`docs/intent/<segment>/`, and the arrow overlay under `docs/arrows/`. Guide:
`docs/project/spec-driven.md`.

The OpenSpec baseline (`openspec/`) was removed; its history is in git, last
present at the commit before the one that removed it. Do not recreate it and do
not add `/opsx:*` commands back. `<!-- openspec: ... -->` comments in spec
files cite that removed baseline. When an LID spec and an old OpenSpec
requirement disagree, the LID spec wins.

## LID
- Mode: Full
- Version: 1.4.2

## Linked-Intent Development (MANDATORY)

**Consult the `linked-intent-dev` skill for ALL code changes.** All changes flow through the arrow of intent in one direction:

```
HLD → LLDs → EARS → Tests → Code
```

- **All changes**: consult the `linked-intent-dev` skill if your harness provides it; otherwise read `docs/lid/workflow.md` before making changes, and if it is missing and `## LID` records no decline, offer the user once to add it from https://raw.githubusercontent.com/jszmajda/lid/v1.4.2/plugins/linked-intent-dev/skills/update-lid/references/workflow-doc.md (on decline, add `- Workflow doc: declined` to `## LID`). The workflow in one line: HLD check → LLD → EARS specs → edge audit → failing tests first → code — inspected at each phase.
- **Bug fixes**: walk the arrow like any other change — find where behavior diverged from intent and cascade from there. No short-circuit.

Each phase's output is inspected — by the user or an inspector they name — before the next begins; ambiguous spec readings go back to the user. **Docs carry current intent, written to be read cold** — write each doc as if authored fresh today, from current intent alone: no narration of how it changed, no meaning that needs the conversation that produced it, no rebuttals to questions only a past discussion raised. Rationale, considered alternatives, and constraints a fresh author would independently write stay; record rejected alternatives and why in the LLD's Decisions & Alternatives table, not as asides in body prose.

**Memory vs. intent.** Before saving durable project knowledge to agent or tool memory, test whether it is project *intent* — would a fresh agent, in any tool, next session, need it to build this system correctly? If yes, record it in the arrow (HLD / LLD / EARS / decision doc), which travels and cascades — not in private, per-tool memory, where intent escapes the arrow. Knowledge about the user or how they like to work stays in memory.

### Navigation

| What you need | Where to look |
|---|---|
| High-level design | `docs/high-level-design.md` |
| Design tree (sub-HLDs, LLDs, their specs) | `docs/intent/` — one folder per node |
| EARS specs | beside each design doc as `{node}-specs.md` in the node's folder under `docs/intent/` |
| Decision docs | `docs/decisions/` (project-level) and `docs/intent/<segment>/decisions/` |
| Arrow of intent overlay | `docs/arrows/index.yaml` and per-segment docs in `docs/arrows/` |

### Terminology

- **HLD**: High-Level Design — single project-level doc at `docs/high-level-design.md`.
- **LLD**: Low-Level Design — detailed component design doc in `docs/intent/`. The design layer is a recursive tree: the root is the HLD, leaf LLDs own EARS, and a component deep enough to outgrow one doc becomes a sub-HLD (HLD-shaped, owns no EARS) with children beneath it. "HLD" and "LLD" are roles by position; depth-2 (one HLD over flat leaf LLDs) is the default.
- **EARS**: Easy Approach to Requirements Syntax — structured one-line requirements beside each design doc as `{node}-specs.md` in the node's folder under `docs/intent/`. IDs are path-concatenated — the root-to-leaf path of the owning segment plus a number — so a prefix grep gathers a subtree. Markers: `[x]` implemented, `[ ]` active gap, `[D]` deferred.
- **Arrow**: the unidirectional chain from vision to code (HLD → LLDs → EARS → Tests → Code). Strictly a DAG of intent.
- **Arrow segment**: the territory owned by one leaf LLD — the LLD itself plus the specs, tests, and code that cite its EARS IDs. The boundary is the leaf prefix. Within-segment cascade is free; across-segment cascade pauses.
- **Cascade**: propagating a change downstream through the arrow so adjacent levels stay coherent.

### Code annotations

Annotate code and tests with `@spec` comments citing EARS IDs:

```
// @spec AUTH-UI-001, AUTH-UI-002
```

Place the annotation at the *entry point of the behavior's implementation graph* — the topmost function or module owning the specified behavior, not every helper. When a behavior spans multiple subsystems (UI + API + database, for example), annotate at the entry point in each subsystem. Tests follow the same rule: annotate the test that directly exercises the spec, not every inner assertion.
