# Third-Party Licenses

## Hermes Agent (design tokens, schemas, icon geometry)

- **License**: MIT License
- **Copyright**: Copyright (c) 2025 Nous Research
- **Source**: https://github.com/NousResearch/hermes-agent
- **Used for**: Portal color/type/metric tokens, `schemas/gateway-contract.openrpc.json`, `schemas/desktop-slash-registry.json`, and the Agents rail robot SVG geometry.
- **Note**: Does not include or reuse Nous Research's Google Cloud OAuth client credentials.

## Embedded Fonts

All embedded fonts are located in `crates/hermes-theme/assets/fonts/` and licensed under the **SIL Open Font License, Version 1.1** (see `crates/hermes-theme/assets/fonts/OFL-1.1.txt`):

| Font | Copyright | License |
| --- | --- | --- |
| `Oswald.ttf` | Copyright 2016 The Oswald Project Authors (https://github.com/googlefonts/OswaldFont) | SIL OFL 1.1 |
| `MonaSans.ttf` | Copyright 2022 The Mona Sans Project Authors (https://github.com/github/mona-sans), Reserved Font Name "Mona" | SIL OFL 1.1 |
| `NotoSansThai.ttf` | Copyright 2022 The Noto Project Authors (https://github.com/notofonts/thai) | SIL OFL 1.1 |

## Key Rust Dependencies

- `gpui-ce` / `gpui_ce_platform` — Apache-2.0 (see Cargo.lock / crate metadata).
- Other crates carry their respective MIT / Apache-2.0 / BSD licenses as declared in Cargo metadata.
