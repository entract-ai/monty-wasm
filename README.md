# monty-wasm

[Pydantic Monty](https://github.com/pydantic/monty) built for `wasm32-wasip1`, with a small shim that exposes Monty's worker protocol and type checker to a WASI host.

`build.sh` pins the upstream Monty tag. Pushing a `v*` tag builds `monty.wasm.gz` and attaches it, with its sha256, to a GitHub release.
