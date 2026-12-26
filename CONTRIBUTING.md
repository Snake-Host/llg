# Contributing to LLG

Thanks for your interest in improving LossLessGaming (LLG). Contributions are welcome.

## Before you start

- For larger changes or new features, open an issue first so we can agree on the approach.
- Do not commit secrets or private configuration: never include `wireguard.conf`, `endpoint.json`, `llg-wg.conf`, Throne runtime databases, or server WireGuard keys/state.
- For security vulnerabilities, please report them privately by email to [mzbekaddour@gmail.com](mailto:mzbekaddour@gmail.com) instead of opening a public issue.
- Keep changes consistent with the existing structure and style, and update the README, `dist/README.md`, or wiki when behavior or setup changes.

## Contributor License Agreement

Before a pull request can be merged, You must read and agree to the [Contributor License Agreement](CLA.md).

In short: You keep copyright in your Contribution, grant the Maintainer the rights needed to distribute it under the AGPL-3.0-or-later **and** under a separate commercial license, and accepted Contributions remain available to the public under the AGPL. See [CLA.md](CLA.md) for the full terms.

By submitting a pull request or patch, You accept the CLA. Confirm this in the pull request checklist. If you contribute on behalf of an employer or other entity, make sure you are authorized to accept the CLA on its behalf.

## Checks

For Rust changes:

```bash
cd rust
cargo check --locked
cargo test --locked
```

For script changes, run syntax checks where possible:

```bash
python3 -m py_compile client/linux/throne-udpspeeder
bash -n client/linux/setup-linux.sh rust/build.sh server/vps-start.sh \
  server/LossLessGaming/udpspeeder/container-start.sh \
  server/LossLessGaming/wg-easy/entrypoint.sh
```

## Pull requests

- Keep each pull request focused on one change.
- Describe what changed and how you tested it.
- Do not force-push over review comments unless asked.
- Make sure the CLA checkbox in the pull request template is checked.
