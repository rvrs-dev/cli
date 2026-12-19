# What leaves this device

These are the requests rvrs makes. The privacy policy for every rvrs surface, with what the API keeps and for how long, is at [rvrs.dev/privacy](https://rvrs.dev/privacy).

## Every run

- Probes and ping packets, to the target and the routers on the way.
- Reverse DNS for each hop, through the system resolver. `-n` turns it off.
- For each public hop address, a lookup of its network and location at stat.ripe.net (RIPEstat), cached for a week. Private addresses are never sent.
- One request to stat.ripe.net for this device's public address, shown in history as PUBLIC.
- Once a day, while lookups are on, the list of internet exchanges and their peering LAN prefixes from api.rvrs.dev, which takes it from PeeringDB. It is matched against hop addresses on this device, so no address is sent for it. A traceroute or an MTR makes the request, and a node makes none.
- The questions of `rvrs dig`: to this device's resolver, to 1.1.1.1, 8.8.8.8 and 9.9.9.9, and to the root, TLD and authoritative servers of the name. One question in dig's output goes to the one server asked.
- The requests of `rvrs bgp`, to stat.ripe.net: the address, prefix or AS number that was looked up (for a hostname, up to eight of the addresses it resolves to), the origin AS with up to 40 of its prefixes, and the AS numbers in the paths, for their holders' names. The prefix and the origin AS number also go to each of your looking glasses. `--no-glasses` leaves those out.

`--no-lookups` turns off everything but the probes, the DNS questions and the requests a BGP lookup is made of. The classic output, as traceroute and mtr print it, asks RIPEstat nothing unless `-A`, `-a` or `-z` asks for networks.

## Updates and the pulse

- Once a day, a look for a newer rvrs: a request to api.github.com for the newest release, or `git fetch` in the checkout rvrs was built from. It sends nothing about you or your runs. `RVRS_UPDATE_CHECK=0` turns it off. Homebrew, .deb and .rpm installs and nodes never check.
- `rvrs update`, `install.sh` and `node.sh` download rvrs from the releases on GitHub. The image is `ghcr.io/rvrs-dev/rvrs`.
- At most every 12 hours, to api.rvrs.dev: how often rvrs was started and how many runs each tool made, with the product (`cli` or `node`), the rvrs version and commit, the system and its kernel release, the architecture, the language, the day and a token that changes every day. Never a target, an address or a result. `RVRS_PULSE=0` or `DO_NOT_TRACK=1` turns it off.

## Signed in

An account is optional. Without one, no run leaves this device.

- Only when you run `rvrs login`: this device's hostname and the rvrs version go to api.rvrs.dev, so you can see what you are confirming. Signed in, `rvrs status` with `RVRS_TOKEN` and `rvrs logout` ask the API about this install.
- Only while signed in: every run you make goes to api.rvrs.dev and is kept in your account, with its target, the addresses and names on its path, this device's source address, public address and interface, and the result. Runs you saved before you signed in go too, and so do your saved runs, cases and favorites. Only you can read them. The runs of your other installs and nodes come back to `rvrs history`. `RVRS_SYNC=0` turns this off. `rvrs logout` revokes this install and deletes what it downloaded, and the runs made here stay.
- Only when you share a run, with `rvrs share` or `S` in the terminal interface: the run becomes a public page that anyone with the link can open without signing in. What it shows starts at your workspace's defaults: unless an owner or an admin changed them, it shows the private network the run started in until you turn Private Networks off, and the public address and the install's name only when you keep them in. `rvrs share --stop` ends the link.
- Only when you ask a node, with `--node`: the tool, the target and the options go to api.rvrs.dev, which hands them to that node.
- Only when you make or change a schedule, with `rvrs schedule`: the tool, the target, its options, the interval and the nodes or the selector it runs on go to api.rvrs.dev, which hands them to the nodes that run it.

## A node

`rvrs node` sends nothing until someone sets it up with a token. Then it makes the runs its workspace asks for and the runs of the schedules it is handed, and sends their results to the API. [rvrs node](node.md) is how to start one.

- It holds one connection to events.rvrs.dev, which tells it when there is work, and claims the runs at api.rvrs.dev. It opens no port.
- Every hour, a heartbeat: the rvrs version, the protocol revision, the system and the architecture, a random word made at each start, the build features, the limits, how many results wait in the outbox, the address families it has a route for, and the tags and location it declares ([A node's tags and location](../schema/node-config.md)).
- Each result is the run's report, with the node's source address, public address and interface. A traceroute, ping or MTR asks stat.ripe.net for the public address unless the run asks for no lookups.
- Its token, its schedules and up to 500 results that wait to be sent stay in its state folder. A result that can't be sent within 7 days is dropped.
- A node built with the `netflix` feature asks fast.com and api.fast.com which Netflix server to measure, and keeps nothing of the answer about its own line.
- It sends the pulse above with the product `node`. Set `RVRS_PULSE=0` in its environment to turn it off.

[What a node does and what it refuses](node-safety.md) has its limits, the addresses it sends nothing to and what the person on the line can expect.
