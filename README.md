# Pictures for Dekopon

A [Dekopon](https://github.com/dekopon-agents/dekopon) agent can use `raster` to shrink, crop and
convert pictures in a chat, join them into a GIF, draw an SVG, and turn a GIF into an MP4 for a chat
that doesn't take GIFs. Each new picture is a file beside the original. Sending it needs the
[asset](https://github.com/dekopon-agents/dekopon-provider-asset) plugin and its `asset.send` grant.

## Install

These steps let Dekopon's [starter](https://github.com/dekopon-agents/dekopon#try-it) save pictures locally.
Use a test photo. Both daemons run as you, so anything running as you can change the policy.
For real writes, run them under separate accounts.

Work in the directory `render.py` made, before starting the daemons.

1. Keep the starter on local files unless your provider set includes `cli-probe`.

   To [pin by digest](https://dekopon-agents.github.io/providers/ship/#install), add
   `ghcr.io/dekopon-agents/provider-raster` to your full provider set in `providers.yaml`.
   In `broker.yaml`, replace the `providers:` list with
   `providerSet: {lockPath: providers.lock.yaml, storePath: store}` and skip to step 2.

   For local files, download the plugin and check it.

   ```sh
   cd providers
   base=https://github.com/dekopon-agents/dekopon-provider-raster/releases/latest/download
   curl -fsSLO "$base/raster-provider.wasm"
   curl -fsSLO "$base/raster-provider.wasm.sha256"
   chmod go-w raster-provider.wasm
   shasum -a 256 -c raster-provider.wasm.sha256
   cd ..
   ```

   In `broker.yaml`, add this under `providers:`

   ```yaml
     - providers/raster-provider.wasm
   ```

2. For either install, add this under `capabilities:` in `broker.yaml`

   ```yaml
     raster:
       constraints: {timeoutMs: 120000}
       capabilities:
         raster.identify: {}
         raster.convert: {constraints: {asset: {attach: true}}}
         raster.gif: {constraints: {asset: {attach: true}}}
   ```

   and these limits for large pictures at the top level. Give `rootPath` its own directory.
   **The broker empties it every time it starts.**

   ```yaml
   assets: {rootPath: broker-assets, maxInFlightBytes: 8388608}
   hostLimits:
     maxTimeoutMs: 120000
     maxMemoryBytes: 536870912
     maxTotalMemoryBytes: 536870912
     fuelByCapability:
       raster.identify: 100000000000
       raster.convert: 100000000000
       raster.gif: 100000000000
   ```

3. Add this to `policies.cedar`. It lets `alice` use the command through the agent `starter`.

   ```cedar
   @id("starter-raster")
   permit(principal == Dekopon::Principal::"alice",
          action in [Dekopon::Action::"raster.identify",
                     Dekopon::Action::"raster.convert",
                     Dekopon::Action::"raster.gif"],
          resource == Dekopon::Provider::"raster")
   when { context has via && context.via == "dekopon-gatewayd"
        && context has agent && context.agent == "starter" };
   ```

4. In `catalog.yaml`, update the read-only `description` and the `instructions` limiting the agent
   to `probe upper`. It can also make local copies with `raster`, starting with `raster --help`.

5. For local files, run

   ```sh
   dekopon-brokerd check broker.yaml
   ```

   For a provider set, check in a private temporary directory separate from the live store.

   ```sh
   dekopon-brokerd check broker.yaml --provider-set providers.yaml --store "$(mktemp -d)"
   ```

   Start the broker and gateway as the starter shows. Put `photo.jpg` in the current directory and ask.

   ```sh
   dekopon-gatewayd fauxlack post --from alice --in dalice --file photo.jpg 'Make a copy of this at most 800 pixels wide, and tell me its size.'
   ```

## What it leaves open

Pictures can come from strangers. The broker's sandbox and limits contain the damage if a picture
exploits a decoder.

## Licence

[MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE), as you choose. The font in `fonts/` is Liberation Sans
2.1.5, unchanged, under the [SIL Open Font License 1.1](fonts/LiberationSans-LICENSE).

Report a security hole
[privately, in the main repository](https://github.com/dekopon-agents/dekopon/security/advisories/new),
not in a public issue.
