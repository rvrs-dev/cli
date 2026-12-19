# The MCP server

How an agent reads a person's rvrs account through the Model Context Protocol. `tools.json` is every MCP tool as the server lists it, with its input and output schemas, `instructions.md` is what the server tells every agent, `skills/` holds the skill it serves, and `fixtures/` holds one reply per MCP tool. This page says what each MCP tool answers and what holds for all of them.

Status: released, with the ten MCP tools below. It reads and draws. It makes no runs and changes nothing. The rvrs API repository serves it at `https://mcp.rvrs.dev`, and a self-hosted install serves it at its own address. Anyone may build an agent that speaks it.

## Speaking to it

- Streamable HTTP at the server's address, one JSON-RPC request per POST. GET and DELETE answer 405, since nothing is held between requests.
- MCP `2026-07-28` first: `server/discover`, and every request on its own with its `_meta`. An agent on the 2025 handshake (`2025-11-25`, `2025-06-18`, `2025-03-26`) gets its `initialize` answered and each later request served without a session.
- Every request carries a bearer token from the identity provider the server names. Without one the answer is 401 with `WWW-Authenticate: Bearer resource_metadata="<server>/.well-known/oauth-protected-resource", scope="openid email profile offline_access"`. The metadata names the provider as the one authorization server.
- The token must be one the provider issued for this server's address (RFC 8707), signed with the provider's keys. A token for anything else is refused.
- The token's subject is the person and its OAuth client is the agent. A token that names no OAuth client (`client_id` or `azp`) is refused. An agent reads nothing until the person allows it on its page in the web app, which shows the name the agent gave itself beside its OAuth client and shows Allow to that person alone.
- Until then an MCP tool answers an agent whose request declares `elicitation.url` with `input_required`: an `elicitation/create` in URL mode, keyed `allow`, for the agent's page with `?via=agent`. The agent opens it for the person. Its retry with `allow` accepted waits up to 50 seconds for the person's Allow and then answers the call. A decline, a cancel or a wait that runs out answers with the page's link as an error result, and so does every call of an agent that declares no `elicitation.url`, which includes every agent on the 2025 handshake.

## The MCP tools

All of them only read, and say so: `readOnlyHint` true, `destructiveHint` false, `openWorldHint` false. Each has a title and an output schema.

| MCP tool | Answers | Takes |
| --- | --- | --- |
| `get_status` | Whose account it is, the workspace and plan, the runs it holds and the newest, the installs by product (`ios`, `cli`, `node`, `mcp`), the nodes and how many are online, and what this agent may read | Nothing |
| `find_runs` | Runs, newest first, as one summary each with a link | `tool`, `target`, `search` (part of a target), `install` (a name or id), `tags` (a selector), `trigger`, `schedule`, `outcome`, `loss`, `since` (`24h`, `7d`, `30d`), `case`, `saved`, `like` (a run id), `limit` (up to 50) and `cursor` |
| `get_run` | One run: who made it and from where, and its report. A run asked of a node that hasn't ended is waited for up to 30 seconds | `id`, and `detail`: `brief` leaves out every probe's sample, `full` keeps them |
| `list_nodes` | The workspace's nodes by name: online or not, when last heard from, version, build features, tags | `tags` (a selector), `limit` (up to 200), `cursor` |
| `compare_runs` | Two to six runs against the first: what they don't share, each figure with its distance from the baseline, and the TTL where each path leaves the baseline's | `ids` |
| `summarize_runs` | A window's runs grouped by origin or by target, each against the window before, with why a group is worth a look, then latency, jitter and loss over time for ping, traceroute and MTR | `window`, `by` (`install`, `target`), and `tool`, `install` and `target` for the latency over time |
| `path_history` | Where the person's scheduled traceroutes and MTRs to one target went over time, from every run however old. A track is one node, tool, address family and probe with its port and TOS byte, as each run measured it. A target's tracks, 12 a page, the busiest first, each with its busiest 20 network paths, its newest 60 periods of days in a row on one busiest path and its newest 60 days with no run, and `omitted` with how many of each are left out. With `track` alone, every network path of that track, 20 a page, so a path seen once is reached. With `track` and `day`, one day of one track: its runs in the order they started, 200 a page, its busiest 20 paths and 10 hop paths, the stretches of the runs on the page, and `omitted`. `page` says what `offset` pages (`tracks`, `paths` or `runs`) and the next offset, or null | `target`, `node` (a name or id), `window` (`7d`, `30d`, `90d`, `1y` or `all`, and `90d` unless given) or `from` and `to` together in its place, `family`, `probe`, `track`, `day` (with `track`) and `offset`. A `node`, `family` or `probe` that contradicts the track is refused |
| `where_paths_go` | Where the measured MTR and traceroute paths of the nodes the person may read go: every source, one source toward its own metro, country, region and continent and every other destination it measured, every source toward one destination, or what crossed a network, an exchange or a place. Each pair with every figure over all of its tracks, a page of the tracks behind them, and what the answer can't say | `source`, `destination`, `group`, `through`, `window` or `week`, `population`, `family`, `pairs` (10 unless given), `tracks` (20) and `offset` |
| `compare_networks` | Two networks whose runs started in one metro or country, A against B over the destinations both measured the same way: the networks of the place, each side's nodes and pair, the matched set and its tracks | `within`, `a`, `b`, `toward`, `window` or `week`, `population`, `family`, `tracks` (20) and `offset` |
| `compare_periods` | Two periods over the tracks measured in both, each track judged worse, better, mixed, no measurable change or too few runs, with the tracks measured in one period alone counted apart and a comparison group of other sources toward the same anchors | `annotation` with `gap` and `later`, or `before`, `after` and `days` with `source` and `toward` or `destination`, and `population`, `family`, `through`, `tracks` (20) and `offset` |

`like` lists the runs of the same tool and target from the same origin, to the same destination address over the same IP family, without the run itself. `compare_runs` names what differs from these fields, plus the probe count, in `differs` before any figure: `tool`, `target`, `address`, `family`, `origin`, `count`.

`where_paths_go`, `compare_networks` and `compare_periods` answer what the web app's Interconnectivity screen and the API's `GET /v1/interconnectivity/paths`, `/networks` and `/periods` answer for the same question, from the same read, over the nodes the person's workspace owns or was shared. They answer only while the agent's Public Address switch is on, since where a node is follows from its public address. Each reads one population, `observatory` (the runs of the published target lists) or `workspace` (the workspace's own schedules that aren't published), and says which. `pairs` and `tracks` change what is listed and never a figure, and `tracks.next` is the offset of the next page, so every track the figures count can be read. A network asked of `compare_networks` is compared as asked or not at all, and one the place has no measured track of compares nothing and says `network-not-measured`. A day that doesn't exist, or a week that isn't a Monday, is refused. `window` `30d` is the 30 whole UTC days before today. With `source` alone, `window` also takes `90d` and `1y`, the whole UTC days before today, and `all`, every run from the day of the first to now, and `from` and `to` take days picked. The answer's `window` says what was asked, what was read and the bounds, and `columns` says whether the figures by week go by the month, as they do past 92 days. While the agent's Private Networks switch is off, a target at a private, link-local or shared address is `(left out)` wherever an answer names it, with every count kept. Every answer has `limitations`, each a `code` and a sentence, which an agent passes on with the figures they qualify: `shares-not-traffic`, `crossing-not-dependency`, `no-other-path-seen`, `unknown-stays-unknown`, `estimates-are-not-checked`, `matched-tracks`, `change-not-cause` and `missing-not-change`, and what cut this read short, such as `window-shortened`, `read-cut`, `evidence-pending` or `tracks-listed`. `links.console` opens the same question on the screen.

A selector is the one `rvrs schedule` and the node protocol take: `isp=telia`, `isp!=telia`, `isp`, `!isp`, `line in (ftth,cable)`, `line notin (dsl,lte)`, joined by commas to mean and.

## A reply

Every successful reply has three parts:

- **Text**, which an agent shows or reads as it is: a status line with facts joined by " · ", times in UTC, and a link for every run, node and list. Agents that read no structured content get the whole answer from it.
- **`structuredContent`**, which matches the MCP tool's output schema. `fixtures/<tool>.reply.json` is an example of each.
- **`_meta`**, for `get_run` only: `dev.rvrs/report` is the report with every sample, for the drawing. A model doesn't read it.

A refused call is a result with `isError` and one sentence that says why and what to do: `No run <id> in this account.`, a page to open, a selector that can't be read.

The report inside a reply is the [run report](../README.md), and every rule under Reading a report holds for it: the sentences are the maker's, a missing figure is absent and never zero, and `interpretation` holds inferences.

## What an agent reads

An agent reads what the server leaves in a report after one rule, applied before any MCP tool works with it, so text, data, comparisons and the drawing all see the same:

- At the start it reads figures, outcomes, interpretations, paths and the names a workspace gave its installs, nodes and tags. The two parts of [What points to a home](../README.md#what-points-to-a-home) are both left out: a hop of the private network the run started in keeps its figures and loses its address and its name, and the line's public address, what gives it away and the origin's location are gone.
- The person turns either part on, for one agent, on its page in the web app: Private Networks and Public Address.
- The sentences go by the same rule. `summary`, `error`, `interpretation` and `sentence`, and a run's summary in a list, lose every address and name the cut took off, matched whole, and while Private Networks is off any private or link-local address they name. What was taken out reads `(left out)`.

## The drawing

`get_run` names `ui://rvrs/run.html` in `_meta.ui.resourceUri`. It is an MCP App (`io.modelcontextprotocol/ui`, `2026-01-26`) with the type `text/html;profile=mcp-app`: one HTML file that loads nothing from the network and asks for no address in its policy. An agent that draws shows the run as the web app does: the status line, the figures, the latency chart with p50 and p95, jitter and loss to switch off, the path by network with each hop opening for its figures, rounds and network, and a DNS run's sources and records. It takes the agent's theme, colors and fonts and keeps rvrs's colors for the data. Open Run asks the agent to open the run's page. An agent that draws nothing shows the text.

## The skill

The server serves one skill through the Skills extension (`io.modelcontextprotocol/skills`): [`rvrs-network-diagnostics-mcp`](skills/rvrs-network-diagnostics-mcp/SKILL.md), with a reference for the report and one of playbooks. It holds the loop with the MCP tools, the rules of evidence of the CLI's skill, the answer, what an agent reads, and when no run answers. `skills/list` lists it, `resources/read` reads its files at `skill://rvrs-network-diagnostics-mcp/<path>`, and `resources/list` lists its `SKILL.md` for agents without the extension. It is served to every agent that signed in, also before the person allowed it, since the same files are here.

## Instructions and prompts

`instructions.md` goes to every agent with `server/discover` and `initialize`. It holds the skill's rules for reading a report and for evidence, and what to say when no run in the account answers a question: which run would, with the command that makes it on the person's own machine, in the iPhone and iPad app or from a node. It names the skill above, which holds the rest.

Three prompts a person picks in their agent, each taking a `target`: `was_it_like_this_yesterday`, `compare_origins` and `collect_evidence`.

## Changes

- Changes are additive. A field, an MCP tool or a value is added and never renamed or given another meaning. A new shape is a new MCP tool.
- A reader ignores fields it doesn't know.
- The app repository copies these files to `packages/schema/fixtures/mcp`, and its tests fail while the server's `tools/list`, its instructions or the skill it serves differ from them. Change them here first.

## Planned

The second release runs: `request_run` and `get_request`, a yes rvrs checks on a web page before a run starts, and requests for several nodes. The third adds cases, favorites, schedules, BGP, saving, comments and sharing, more drawings, and `rvrs mcp`, the same MCP tools served over stdio for this device.
