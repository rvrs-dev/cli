# What leaves this device

These are the requests rvrs makes.

- Probes and ping packets, to the target and the routers on the way.
- Reverse DNS for each hop, through the system resolver. `-n` turns it off.
- For each public hop address, a lookup of its network and location at stat.ripe.net (RIPEstat), cached for a week. Private addresses are never sent.
- Once a day, while lookups are on, the list of internet exchanges and their peering LAN prefixes from api.rvrs.dev, which takes it from PeeringDB. It is matched against hop addresses on this device, so no address is sent for it. A traceroute or an MTR makes the request, and a node makes none.
- One request to stat.ripe.net for this device's public address, shown in history as PUBLIC. The classic output skips it.
- The questions of `rvrs dig`: to this device's resolver, to 1.1.1.1, 8.8.8.8 and 9.9.9.9, and to the root, TLD and authoritative servers of the name. One question in dig's output goes to the one server asked.
- The requests of `rvrs bgp`, to stat.ripe.net: the address, prefix or AS number that was looked up (for a hostname, up to eight of the addresses it resolves to), the origin AS with up to 40 of its prefixes, and the AS numbers in the paths, for their holders' names. The prefix and the origin AS number also go to each of your looking glasses. `--no-glasses` leaves those out.
- Once a day, a look for a newer rvrs: a request to api.github.com for the newest release, or `git fetch` in the checkout rvrs was built from. It sends nothing about you or your runs. `RVRS_UPDATE_CHECK=0` turns it off.

- Only when you run `rvrs login`: this device's name and the rvrs version go to api.rvrs.dev, so you can see what you are confirming. Signed in, `rvrs status` with `RVRS_TOKEN` and `rvrs logout` ask the API about this install.

- Only while signed in: every run you make goes to api.rvrs.dev and is kept in your account, with its target, the addresses on its path, this device's source and public address and the result. Your saved runs, cases and favorites go there too. Only you can read them. `RVRS_SYNC=0` turns this off, and so does `rvrs logout`.

- Only when you share a run, with `rvrs share` or `S` in the Console: the run becomes a public page that anyone with the link can open without signing in. What it shows starts at your workspace's defaults: unless an owner or an admin changed them, it shows the private network the run started in until you turn Private Networks off, and the public address and the install's name only when you keep them in. `rvrs share --stop` ends the link.

- At most every 12 hours, to api.rvrs.dev: how often rvrs was started and how many runs each tool made, with the rvrs version, the system, the architecture, the language and a token that changes every day. Never a target, an address or a result. `RVRS_PULSE=0` or `DO_NOT_TRACK=1` turns it off.

- Only when you make or change a schedule, with `rvrs schedule`: the tool, the target, its options, the interval and the nodes or the selector it runs on go to api.rvrs.dev, which hands them to the nodes that run it.

- A node, once nodes are released: a node sends what a run on this device sends, toward the targets its workspace asks for or schedules, and nothing until someone set it up with a token. [What a node does and what it refuses](node-safety.md) has its limits, the addresses it sends nothing to and what the person on the line can expect.

`--no-lookups` turns off everything but the probes, the DNS questions and the requests a BGP lookup is made of. An account is optional. Without one, no run leaves this device.
