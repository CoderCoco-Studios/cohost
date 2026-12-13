---
node: high-level-design
---

# Decision: the desktop app is the only operator surface

## Context

The operator can drive cohost through two programs over one control plane: the desktop app, which shows the dashboard, and a command-line program, `cohostctl`, with thirteen commands. Most of those commands repeat what the Services screen does (status, start, stop, restart, launch, rebuild, stop-all, restart-all, consolidate). Five things only the command line does: re-embedding the memory store (`reembed`), delivering credentials on demand (`deliver`), the latency report (`latency`), running the project's own Docker Compose command with the stack's files, profiles and images (`compose`), and acting on Redis or Postgres for one command (`--advanced` on a service command; the app takes the switch at its start).

Two programs over one control plane cost more than the second one returns. Each lifecycle rule is specified, tested and documented twice. The two can act at once, which is why a lifecycle lock spans processes. The command line is TypeScript while the control plane is the Rust crate the app links, so keeping it means a napi wrapper with jobs, polling and a live handle whose only purpose is to let a second surface reach code the first one already links (HLD tenets 11 and 12).

The owner wants one surface: the desktop app, with no operator command line.

Not everything that calls `cohostctl` is the operator. The installer and the `infra:up` and `infra:down` tasks call `cohostctl compose` so the containers they start get the GPU overlay and the engine images a Launch would use; the developer's performance baseline harness, from which the latency budget is set (HLD, Latency budget and Success Metrics), calls `cohostctl latency`.

## Decision Elements

Gates:

- **One implementation of the control plane** (inherited, HLD tenet 11). An option in which a second program re-implements a lifecycle rule, the Compose command or the latency report fails.
- **Every Compose command cohost runs is built by the one argv builder** (inherited, [config in one place](config-in-one-place.md)). An option in which a script starts a container with a hand-written `docker compose` line, and so without the overlay, the derived profiles and the settings' images, fails.
- **The owner types no command to operate cohost** (owner direction). Once cohost is installed, `mise run app` starts it and everything else is done in the app; an option in which the owner runs a second command, or a task that wraps one, to operate or prepare the stack fails. The app itself may run Docker Compose or anything else. Installing and building are commands, and a developer's build, test and dev-loop tasks are outside the rule.
- **A unit can be started without the app** (inherited, HLD tenet 6 and the dev loop). The container healthcheck and the unit runner are how a container reports health and how a host-run unit gets its projection and credentials; an option that removes them fails.

Weighted criteria:

- **One surface for the operator** (major, owner direction): everything the operator does to a running cohost is in the app, and no page of the guide tells them to type a command to operate it.
- **Less code and fewer specs** (major): what is deleted, and what no longer has to be built.
- **No language boundary added for tooling** (moderate, HLD tenet 12): a tool that needs the control plane links the crate.
- **Measurement stays repeatable** (moderate): the latency report can still be taken by the developer's baseline harness, since the latency budget is set from repeated runs.

## Options in the Domain

### Keep `cohostctl` in TypeScript over a napi wrapper

The control pass of native-core as designed: `cohost-control-node` with jobs and polling for long actions, a tracker handle, the lifecycle lock taken inside each call, and `@cohost/control` as a facade whose main caller is the command line. It keeps two operator surfaces and builds the largest boundary in the repository for the smaller of them. It fails the owner's direction and scores worst on code and on the language boundary.

### Rewrite `cohostctl` as a Rust program

A binary that links `cohost-control`, with the same commands. No wrapper, one implementation. It still leaves two operator surfaces, the lifecycle lock across processes, and every lifecycle rule specified for both.

### The app alone, with the app's own program taking commands

The binary `cohost` would answer `cohost compose ...` and `cohost latency` when started with those arguments. It keeps one program, but that program is then both the app and a command line, with a second start path that opens no server and takes no instance lock; the rules of the desktop-app segment (one instance, one start path, the window or the headless server) each gain an exception.

### The app alone for the operator, and two script-only tasks

The operator's surface is the app, and two small Rust programs of the control crate, reached only as `mise` tasks, serve the scripts: one runs the project's Docker Compose command for the installer and the `infra:*` tasks, the other prints the latency report. It keeps the installer's pull and smoke steps as they are. It fails the owner's gate: the tasks are commands the owner or a script on the owner's behalf still runs to prepare the stack, and a Compose task is `cohostctl compose` under another name.

### The app alone (chosen)

The app is the one program that operates cohost, and the one place Docker Compose is run from. What only the command line offered moves into it or goes away:

- **Re-embed** becomes a stack action beside Consolidate.
- **The latency report** becomes a view in the app over a read route.
- **Credential delivery** is already the app's: it delivers at its start and while it runs, so there is nothing to run by hand.
- **Redis and Postgres** stay behind the app's `--advanced` start flag.
- **The hand-run Compose command** goes away. Every container cohost starts is started by the app. The installer pulls no image and starts no container: it installs the toolchain, builds, seeds the settings store, sets the control token and builds the docs, and the first Launch pulls the images and the models, with its progress in the app's build log. The `infra:up` and `infra:down` tasks go away: a developer who runs services on the host starts the infrastructure units from the Services screen.
- **The baseline harness** reads the latency report from the app's route, so the report has one implementation.

The container healthcheck and the unit runner stay as they are, TypeScript entry scripts of `@cohost/control` over `@cohost/bus` and `@cohost/store`. They are the package's whole content.

## Selection

The app alone (owner decision: "Things need to be done from all within the UI. If the UI calls compose or anything that's fine but I shouldn't have to call anything"; `mise run app` is the launch command). It is the only option that passes the owner's gate, and it deletes the most and builds the least. The Rust rewrite and the wrapper keep the second surface; commands on the app's own program and the script-only tasks keep a command line under another name.

What it obliges downstream:

- `cohostctl` is removed: its entry point, its `mise` task, the `deliver` task, and every CTRL-CLI requirement. The audit record's `by` is `dashboard` alone (control-plane, event-bus).
- The control plane's TypeScript implementation is deleted with no wrapper built in its place. `cohost-control-node` does not exist; `@cohost/control` holds the healthcheck and the unit runner and is not a facade. The native-core requirements for the control wrapper, its jobs and its tracker handle, and the control benchmark and its gate, are removed; the crate's parity is its own Rust tests, which the app already depends on (native-core).
- The container health test has one implementation, the TypeScript one the containers run; the crate keeps none (control-plane).
- The stack gains a Re-embed action with the rules of Consolidate (refused while memory runs), and the dashboard gains a latency view over a read route that returns the report for the last N events (control-plane, dashboard-server, dashboard).
- The installer starts no container and pulls no image, and its smoke probes of Redis, Postgres and Ollama go with them; what a first Launch reports in the app is the check that the stack came up. The `infra:up` and `infra:down` tasks are removed (deployment).
- The baseline harness starts the stack through the app and reads the report from the app's latency route (control-plane, deployment).
- What tests and the dashboard UI's fixtures read from `@cohost/control` (the manifest, the unit descriptors, the Docker program's resolution) comes from a file the crate generates at build time or from the crate's own tests (module-contract, dashboard).
- The guide's pages that tell the operator to run `cohostctl`, or `docker compose` by hand, name the app's screen instead; the command reference lists the tasks that remain (docs-site).

It forecloses two things. Operating cohost from a terminal with no app running: starting or stopping one service by name needs the app, which runs headless when no window can open and is reachable in a browser at its address. And an install that ends with the images already pulled: the first Launch is the slow one.

Open for the control-plane design: whether the lifecycle lock still spans processes. With one app instance (desktop-app) and no second program that acts on the stack, its second holder is gone; the remaining case is two checkouts' apps sharing one data directory, which the instance rule may already exclude.

The rule covers every operating command, not `cohostctl` alone (owner decision: "Build commands are fine but for the app. It all needs to be operational from the UI. So if we install the UI no cli commands"). Installing and building cohost are commands, and so are a developer's build, test and dev-loop tasks. Everything done to an installed cohost is done in the app. Each command below gets a place in the app, designed in its own segment, and its task is removed once the app covers it:

| Command today | What the app has to offer |
| --- | --- |
| `mise run reflect` | The reflection pass as an action of the app |
| `mise run config:get`, `config:set`, `config:reset`, `config:secret`, `config:personality` | Already the Settings screen and the personality editor |
| `mise run config:token`, `config:key`, `config:reset-credentials`, `config:listener-key` | Setting and replacing the control token, showing and confirming the recovery key, restoring the master key from it, resetting the credentials, and whatever needs the listener key, from the app |
| `mise run config:export`, `config:import`, `config:backup`, `config:restore`, `config:check` | Export and import, backups and restoring one, and the list of what stops the store's use, as screens; the last two also in the app's recovery mode, which is what opens when the store cannot be used |
| `mise run config:project` | Nothing to run: the app writes every projection before it starts a unit |
| `mise run dashboard:unlock` | The app's window is unlocked when it opens, and it shows the link that unlocks another browser; with no window, the app prints that link when it starts |
| `mise run desktop-audio` | The app starts and stops the desktop audio helper |

Two cases have no running, unlocked app to click in, and each needs a screen of its own: a settings store that cannot be opened (the app's recovery mode) and a lost control token (the app's window, which needs no token, replaces it).

Fit: the selection would flip toward a Rust `cohostctl` if cohost were operated on a machine where the app cannot run at all, headless included.

## What moves where

| `cohostctl` command | Where it is afterwards |
| --- | --- |
| `status` | The Services screen |
| `start`, `stop`, `restart` | The Services screen; `--advanced` is the app's start flag |
| `launch`, `rebuild`, `stop-all`, `restart-all` | The Services screen's stack actions |
| `consolidate` | The stack's Consolidate action |
| `reembed` | A new stack action, Re-embed |
| `deliver` | Nothing to run: the app delivers at its start and while it runs |
| `latency` | A latency view in the app |
| `compose` | Nothing: the app starts every container |
