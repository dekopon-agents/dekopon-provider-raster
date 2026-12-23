# dekopon-provider-raster

A Dekopon provider. `dekopon-provider-raster` shrinks, crops and converts the pictures in a chat, and makes GIFs of them.

It does nothing yet: the `raster` command word has a help page and no features.

## Building and testing

With [provider-workflows](https://github.com/dekopon-agents/provider-workflows) cloned next to this repository:

```sh
../provider-workflows/build.sh                     # writes raster-provider.wasm
DEKOPON_PROVIDER_COMPONENT=$PWD/raster-provider.wasm cargo test --locked
```

Licensed under either of Apache-2.0 or MIT, at your option.
