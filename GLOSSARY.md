# rvrs glossary

One word per thing, in every repo, document, screen, command and API field. The industry's own terms (hop, ASN, RTT, NXDOMAIN) and their casing are in the voice skill (`.claude/skills/rvrs-voice/SKILL.md`); this file names rvrs's own things. Identical copies live in the app (`../ios-app`), API (`../app`), CLI (`../cli`) and site (`../site`) repos. Change them together.

## Running things

| Term | Meaning | Not |
| --- | --- | --- |
| **tool** | One of traceroute, MTR, ping, iperf3, DNS and BGP. On the command line a tool is a subcommand named after the original (`rvrs traceroute`, `rvrs dig`). | feature, test type, check |
| **target** | What the person typed: a name or an address, with a port where the tool takes one. | destination (before it resolves), endpoint, URL |
| **host** | A name or address rvrs knows something about: a hop, a favorite, a resolver. A target is the host a run aims at. | node, server (unless it is one) |
| **destination** | The address a target resolved to, and the last hop of a path that reached it. | target (after it resolves) |
| **steering** | How a service picks the server a line reaches: by DNS, by anycast, or by naming it in an answer, as Netflix does through fast.com. A run steered by a service measures the server it named. | redirect, mapping |
| **anchor** | A target at a known place that stays the same for years: a host with a unicast address, often a RIPE Atlas anchor. Observatory nodes measure regional anchors, in their metro and country and across the nearest borders, and worldwide anchors, the same for every node. A connectivity anchor is in a place a node's country exchanges traffic with, picked by hand to follow how two places reach each other. | landmark, beacon, reference server, node (a node makes runs) |
| **run** | One tool, against one target, from one origin, once. Everything rvrs saves, lists, shares and uploads is a run. A traceroute run may be called a trace, a DNS run a lookup and an iperf3 run a test where that reads better. The general word is always run. | job, session, measurement, check, scan |
| **result** | What a run measured, as a person reads it: the hop table, the chart, the records. | output (except for a command's text), response |
| **report** | A run as data (`RunReport`): `measured`, `hops`, `records` and `outcome` are observations, `interpretation` holds the inferences, `sentence` is one plain line. It is what `--json` prints, what Shortcuts receive, what the API stores and what MCP will return. | payload, export, result (for the data format) |
| **outcome** | How a run ended: reached, exhausted, stopped or failed. A run a node was asked for and would not make ended refused. | status, result |
| **state** | Where a run stands: requested, running, ended or expired. A run made on this device is ended as soon as it is kept. A run asked of a node waits (requested), is being made (running) and ends, or expires when the node never made it. | status, phase, progress |
| **trigger** | How a run came to be made: manual when a person started it on a device, request when a person asked a node for it, schedule when a node made it on a schedule. | source (sources are DNS resolvers), origin (where a run was made from), cause |
| **request** | One ask for a run, of one node or of several nodes at once. It has an id and owns the runs the nodes make, each with its own id. A run made this way has the trigger request. | job, task, order, batch |
| **status line** | The line of facts under a result's title, while the run is live and after it has ended: "Running · 4 hops so far", "Reached 1.1.1.1 · 6 hops · 10.3 ms". | headline, subtitle |
| **summary** | A run in one line of facts: "6 hops · 12.4 ms". | headline, title |
| **interpretation** | What a result likely means. Always worded as an inference and kept apart from what was measured. | insight (as a noun for output), diagnosis, analysis |
| **verdict** | An interpretation with a title: a few words that state the finding, then one or two sentences of evidence ("Stable", "Resolvers disagree"). | score, grade, rating |
| **continuous mode** | MTR or ping repeating until stopped. | live mode, repeat, monitoring |

## Inside a run

| Term | Meaning | Not |
| --- | --- | --- |
| **probe** | One packet a probing tool (traceroute, MTR, ping) sends and waits on. Ping and MTR count them as packets ("10 pkt"), as the original tools do. A probe is never a place. | a node, a measurement point |
| **round** | One probe to every hop, sent together. A traceroute sends a few rounds back to back, MTR one a second. | pass, cycle, run |
| **reply** | What comes back for a probe. No reply before the wait runs out is a loss. | response, answer (answers are DNS) |
| **wait** | How long a probe may take to answer before it counts as a loss. | timeout |
| **sample** | The RTT of one reply. | data point, measurement |
| **hop** | One router on the path, numbered by TTL. | node, step |
| **path** | The hops from the origin to the destination, in order. | route (a route is what BGP announces), trace |
| **network** | The autonomous system a host belongs to: its ASN and name ("AS13335 Cloudflare"). | provider, ISP (unless it is one), owner |
| **responder** | An address that answered at a hop. A hop has more than one when the path splits there or changes during a run. A responder change is another address answering 5 times in a row, which a route change or a balancing router can cause. | router (unless it is known to be one), route change |
| **IX** | An internet exchange: a shared network where networks connect to each other. A hop that answers from an address of that network is at the IX. rvrs knows the exchanges PeeringDB lists. Docs may name it IXP once, so a search finds it. | IXP (in copy), exchange point, peering point |
| **lookup** | Asking a directory about a name or address. A DNS run is a lookup. Reverse DNS and RIPEstat lookups add names and networks to hops and can be turned off. | enrichment, resolution |
| **source** | One resolver that answered in a DNS run: the device's, a public one or the authoritative one. | server, origin |
| **answer** | The records a source returned. | reply, response |

## Routing

The BGP tool's words. They are the industry's own; the table fixes which one rvrs uses where two exist.

| Term | Meaning | Not |
| --- | --- | --- |
| **route** | A prefix as one origin AS announces it. RPKI results belong to a route, never to a network or a company. | path (the hops of a run), announcement (the act) |
| **prefix** | A block of addresses in CIDR form, `203.0.113.0/24`. | subnet, range, network |
| **network** | An AS: who holds it, what it originates, who it is seen next to. Written `AS64500`. | ASN (that is the number), provider, company |
| **origin AS** | The network that announces a prefix. Always "origin AS" or "origin network"; a bare "origin" is where a run was made from. | origin, owner, source |
| **holder** | Who an AS number or prefix is registered to. It can differ from the brand that runs the network. | owner, operator |
| **collector** | A route collector (RIPE RIS): it records the routes its peers send. | probe, monitor, node |
| **collector peer** | A router that sends its routes to a collector. Visibility is counted in collector peers. | vantage point, probe |
| **looking glass** | A service that shows the routes its own routers hold. In rvrs, one the user added: it is asked for the prefix on every BGP lookup. Four types are read today: Alice-LG (an exchange's route servers), lg.cgi, hyperglass and bird-lg-go (an operator's own routers). | collector (those are RIPE RIS), LG (in copy), mirror |
| **route server** | A router at an internet exchange that passes members' routes on. A looking glass lists what its route servers hold; a route there is accepted or filtered, and one is the best. | collector, peer, server |
| **AS path** | The networks a route crossed from a collector peer to the origin AS. An observation from that peer, never this device's path. | route, trace |
| **origin validation** | The RPKI check of one route against the ROAs that cover it. Five results, in these words: Origin authorized, Wrong origin ASN, Prefix too specific, No ROA found, Unable to check. Badges say Valid, Invalid, Not Found, Unknown. | RPKI status of a network, secure, verified, safe |
| **ROA** | A signed statement that an AS may originate a prefix up to a maximum length. | certificate, authorization record |
| **upstream, downstream** | A network seen before or after another in AS paths. An observed position, worded as such. | provider, customer, peer (those are contracts) |

## Where a run happens

| Term | Meaning | Not |
| --- | --- | --- |
| **this device** | The phone, tablet or computer rvrs is running on, in the app and on the command line alike. The default origin. | local, localhost, this machine, client |
| **node** | A machine somewhere else that runs rvrs tools on request: a server, a Raspberry Pi, a router. It runs the same binary as the CLI (`rvrs node`), and `--node <name>` or the app's "Run from" picks one. It signs in with a token, and its runs belong to the workspace. | probe, agent, sensor, vantage point |
| **shared node** | A node its workspace lets another workspace use, at one of two levels. Read shows the node and every run it made. Run also lets that workspace ask it for runs, and those runs belong to whoever asked. The node stays in its own workspace, which alone changes it, puts schedules on it and stops sharing it. | guest node, public node, borrowed node, share link (that is a run's) |
| **token** | A node's credential: one per node, made in the web app or received when the node enrolls, and revoked without touching another node. People sign in with a login. | API key, secret, password |
| **enroll** | A node joining a workspace by itself: it trades an enrollment token for a token of its own. | register, onboard, adopt, provision, activate |
| **enrollment token** | What a node enrolls with. It enrolls a set number of nodes before it expires and does nothing else. No image carries one. | join token, provisioning key, bootstrap token, claim code |
| **build feature** | A part of rvrs a build can leave out: a tool, the TCP probe, the path MTU check, the Console. A node says which ones it has. Every build has all of them unless it was made without some, and an update keeps what was left out. | capability, module, plugin, feature (for a tool) |
| **origin** | Where a run was made from: this device or a node, with its interface, source address, public address, network, tags and location. | source (sources are DNS resolvers), vantage point |
| **fleet** | A group of nodes picked by a selector on their tags, such as every node with `isp=telia`. A workspace can have several fleets, and a node can be in more than one. | cluster, pool, every node of a workspace |
| **limit** | What a node allows itself, whatever it is asked: runs at once, runs a minute, and packets, seconds and report size per run. Its owner sets them, up to a ceiling the build carries. | quota (a plan's), rate limit (the API's) |
| **allowed range** | A range of private or shared address space a node's owner lets it send packets to, for diagnostics on their own network. It is written where the node is set up, and the API never sets one. | allowlist, whitelist, exception, exemption |
| **node's owner** | Whoever set a node up on its device and writes its settings there: its limits and its allowed ranges. An owner of a workspace is a role in the web app and may be someone else. | operator, host, admin |
| **stop all nodes** | An owner or an admin holding every node of a workspace at once: their tokens are refused until the nodes are resumed, and none is revoked. A run is stopped by whoever asked for it. | pause, suspend, disable, kill switch, stop a fleet |
| **schedule** | A run a node repeats at an interval: a tool, a target and where it runs, which is the nodes it names, the nodes a selector matches, or every node of the workspace. Each node keeps the schedules it runs and repeats them by itself. The runs it makes are scheduled runs. | check, monitor, job, cron |
| **target list** | Targets a group of nodes measures with MTR, kept for years: anchors, or the services people use. A regional list runs on the nodes of one region, a worldwide list and the lists of services on every Observatory node. Each target becomes a schedule per address family on the list's selector, which only the list changes. | anchor set, target group, measurement group, monitor |
| **alert** | The message sent when a scheduled run's result changes. | notification (those are the system's), alarm |

## Between a node and the API

The words of the node protocol, which is written down in the CLI repo (`schema/node-protocol`). People rarely read them on a screen. Routes and fields use them.

| Term | Meaning | Not |
| --- | --- | --- |
| **event stream** | The one connection a node holds open to the API. A node is online while it holds it. | socket, channel, tunnel, subscription |
| **wake-up** | The event that tells a node there is work. It says nothing about the work. | push, notification, signal |
| **claim** | A node taking the runs that wait for it. To claim. | pull, poll, fetch, pickup |
| **lease** | A node's hold on a run it claimed, for a limited time and renewed while it works. | lock, reservation |
| **attempt** | One claim of a run. A run whose lease ran out can be claimed again, as the next attempt. | retry, try |
| **heartbeat** | What a node tells the API about itself: its version, its build features and its limits. | ping (ping is a tool), keepalive, check-in |
| **outbox** | Where a finished run waits on a device until the API has it. | queue, buffer, spool |

## Keeping runs

| Term | Meaning | Not |
| --- | --- | --- |
| **history** | Every run kept, newest first: on the device, and for a person who is signed in also in their account, where it holds the runs of all their installs. The Console's Recent section shows the newest of it. | log, recents (as the name of the store), archive |
| **Recent** | The Console section that lists the newest runs in history. A section title, not a second store. | history (for the section) |
| **saved run** | A run kept on purpose, in a case or on its own. Saved runs do not expire with history. To save. | bookmark, pin, favorite |
| **case** | A named set of saved runs, from any tool and any origin, collected to look into one question: read together, stepped through, compared. A saved run can sit in several cases or in none, and a case holds any number of runs. | bookmark, group, folder, collection, investigation, incident, ticket, tag (a tag sits on an install) |
| **favorite** | A host kept on purpose. A favorite is a host and never a run. | saved target, saved run |
| **library** | What a person keeps on purpose, as their account holds it: favorites, saved runs and cases. The same on every device they sign in on. A word of the API and the docs; a screen says Favorites, Saved or Cases. | collection, bookmarks, sync data |
| **tag** | A key and a value on an install, such as `isp=telia`, `line=ftth` or `region=dk-south`, to filter and pick origins by. A node declares its tags in its configuration and a person edits them on the web, and a run keeps its origin's tags as they were when it was made. | label, category, folder |
| **selector** | A filter on tags: `isp=telia`, `isp!=telia`, `isp`, `!isp`, `line in (ftth,cable)` or `line notin (dsl,lte)`, joined by commas to mean and. | query, label selector |
| **comment** | Text with its author and time, written on an install, a run or a case, so the people who read it later know what happened. | note, message (messages go to the rvrs team) |
| **annotation** | A dated event written down so runs can be read against it later: a cable going live, maintenance, a new peering. It has a start, sometimes an end, and a scope: nodes, a selector, a metro or a country. A metro or a country matches the runs that start there, end there or either, by where the node and the anchor were at the time. It gives context and never says what caused a change. On the Observatory an operator publishes an annotation, and one a signed-in person sent in shows as proposed until an operator accepts or rejects it. | comment (text on an install, a run or a case), event (alone), marker, note, incident |
| **location** | Where an install is: coordinates at a precision (exact, area or city) and a place such as "Esbjerg, DK". A person or a node's configuration sets it. A location suggested from an address is approximate and is never kept until a person saves it. | position, geolocation, GPS |
| **comparison** | Two or more runs of the same tool side by side, often from one case: the same target from different origins, or the same origin at different times. | diff (a diff is what a comparison shows), benchmark |
| **account** | A person's rvrs identity. Accounts are optional and never needed to run a tool on this device. | profile, user (in copy) |
| **workspace** | What a team shares: its accounts, installs, nodes, runs, tags, comments and schedules. A person alone has a workspace of one. | organization, org, team, tenant |
| **sign in** | Prose and buttons say "sign in" and "sign out". The command is `rvrs login`, as `gh` and `docker` spell theirs. | log in, authenticate (in copy) |
| **run page** | A run on rvrs.dev, rendered the way the app's result screen shows it. Only a run saved to an account has one. | permalink, report page |
| **share link** | The link to a run page. | URL, permalink |
| **home details** | What in a report points to the line a run was made from: its private network, its public address and what gives that away, a location. A share shows the private network unless Private Networks is turned off, and leaves the public address out unless the person sharing keeps it in. | personal data (the law's word, and wider), PII, sensitive fields |
| **private network** | The network a run starts in, behind the line's router: a private source address, the hops at private addresses before the first hop that is anyone else's, and a resolver there. Private Networks is the option on a share that shows it, and it is on unless someone turns it off. | LAN (in copy), internal network, home network |

## Surfaces

| Term | Meaning | Not |
| --- | --- | --- |
| **app** | rvrs for iPhone and iPad. | client, mobile app |
| **CLI** | The `rvrs` binary on macOS and Linux. | client, command-line tool (after first mention) |
| **rvrs Console** | The web platform at app.rvrs.dev where a workspace's runs are read as network intelligence: Overview, Blast Radius, Paths, Networks, Interconnectivity, Carriers, Latency, schedules, annotations and nodes. "The Console" after the first mention. In the site's and the CLI's copies since 2026-12-19. The app's and the iOS app's copies still call the CLI's interface the Console. | dashboard, portal, web app (in copy) |
| **terminal interface** | The CLI's interactive terminal interface: the full-screen screen `rvrs` opens when run without a command, where a run starts. The app's first tab is its counterpart on iPhone and iPad. | Console (that is the web platform), TUI (in copy) |
| **skill** | An agent skill: instructions that teach an AI agent to diagnose a network with rvrs. `rvrs-network-diagnostics` runs the CLI, for an agent with a shell, and is also packaged as a plugin. `rvrs-network-diagnostics-mcp` reads the account through the MCP tools, and the MCP server serves it. Both live in the CLI repo. | integration, extension, MCP (that is the server) |
| **MCP server** | `mcp.rvrs.dev`: where an agent such as Claude or ChatGPT reads a person's rvrs account through the Model Context Protocol, signed in as that person. It reads runs, nodes and summaries and draws a run's result in the chat. | MCP (alone), connector, integration, API (that is api.rvrs.dev) |
| **MCP tool** | What an agent calls through the MCP server, such as `get_run` or `find_runs`. The word tool alone is one of rvrs's six. | tool (alone), function, endpoint, command |
| **drawing** | A run's result as an agent shows it in a chat: the chart, the figures and the path, drawn as the web app draws them, for a person to move over and open. An MCP App in MCP's own words. | widget, card, embed, preview (a share link's image) |
| **web app** | The rvrs Console, in code and in older pages. Copy says rvrs Console. | dashboard, portal |
| **site** | The public page about rvrs: what it is and where to get it. One page, with no accounts and no runs. | web app, landing page, homepage, website |
| **try shell** | The shell at `ssh cli.rvrs.dev`: the rvrs CLI on an rvrs server, open to anyone without an account. Its runs start from that server, and their history ends with the session. | demo, sandbox, playground |
| **admin app** | The operator's view in the API repo: pulses and the waitlist. | dashboard, backend |
| **API** | api.rvrs.dev. | backend, server (in copy) |

## Operating rvrs

| Term | Meaning | Not |
| --- | --- | --- |
| **install** | One copy of one product (the app, the CLI, a node) on one device, known only by a random ID made at first start. Every install is its own entry. Signing in attaches an install to an account, and the account's workspace groups them. The app and the CLI sign in with a login and act for a person: they send runs, read history and ask nodes for runs. A node signs in with a token and acts for its workspace: it sends runs and takes requests. An agent connected through the MCP server is an install too: it signs in at the identity provider and reads for the person who allowed it. | user, device (in counts), client |
| **small build** | rvrs without the Console, built for size, for servers and for routers with little flash. | node build, lite, minimal |
| **product** | Which rvrs an install is: `ios`, `cli` or `node`, or `mcp` for an agent connected through the MCP server. Pulses and reports name the first three. | platform, client, surface |
| **pulse** | The anonymous daily signal that an install was used: product, version, system, opens, runs per tool. Never a target, address or hostname. | telemetry event, analytics, heartbeat, ping |
| **waitlist** | The list of email addresses waiting for accounts and nodes. | newsletter, signup |

## Rules

- A word in the "Not" column is not wrong English. It means something else here, or nothing. "Probe" is the sharpest case: RIPE Atlas calls its devices probes, rvrs calls them nodes, and a probe is always a packet.
- "Agent" means an AI agent that uses rvrs through the skill and the CLI, or through the MCP server. A node is not an agent.
- Network monitoring, anomaly detection and network intelligence are rvrs's own terms since 2026-12-19 (the rvrs Console's product words). Alerts are not released. <!-- voice: ok -->
- Type names in code may differ from the term for historical reasons (`TraceRun` holds a run of any tool, `RecentStore` holds history). Rename them when the code is touched for another reason. Prose, UI copy, flags, API routes and JSON fields use the glossary term from the start.
- A new concept gets a row here before it gets a screen, a flag or a route.
