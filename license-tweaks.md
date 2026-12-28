# license-tweaks.md

Local application of the bevry-vibes skills [license.md](https://github.com/bevry-vibes/skills/blob/main/license.md) — see the upstream [local tweaks pattern](https://github.com/bevry-vibes/skills#local-tweaks-pattern).

The canonical local-tweak filename `license.md` cannot coexist with `LICENSE.md` on the default case-insensitive APFS volume, so this file carries the same content under a distinct name.

## this project's tweaks

- Isocast is a fork of the dual-licensed upstream project at https://github.com/anomalyco/isocast. The upstream `LICENSE-MIT` and `LICENSE-APACHE` files stay in place and cover the inherited Isocast code.
- New work authored in this fork is licensed under the Reciprocal Public License 1.5 in [LICENSE.md](LICENSE.md).
- The README states both licences so users can tell which terms cover inherited code and which cover new code.
- If `anomalyco` chooses to upstream fork changes, the upstreamed fork code may be released under upstream's existing licences, MIT OR Apache-2.0. RPL-1.5 applies to this fork's own distribution, not to code upstreamed under this grant.
