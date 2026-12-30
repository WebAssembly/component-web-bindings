# Component Model Web Bindings

This repository ~~contains~~ will contain automatically-generated bindings to web APIs using the [WebAssembly Component Model](https://github.com/WebAssembly/component-model).

> [!WARNING]
> The WebAssembly Component Model, browser support for WebAssembly components, and these bindings are all experimental. Breaking changes should be expected at all levels of the toolchain. At this time, components cannot be used on the web without enabling experimental browser features.


## Contributing

At a high level, this repository works through the following pipeline:

```
Reference WebIDL ---> WIT + metadata ---> Language bindings
```

- **Reference WebIDL:** WebIDL from [Webref](https://github.com/w3c/webref) is vendored to serve as the primary definition of Web APIs. Additional WebIDL is sourced from [Gecko](https://github.com/mozilla-firefox/firefox/) to provide information about whether various APIs can throw. The reference WebIDL is vendored and patched to remove unsupported APIs or otherwise make modifications for compatibility.
- **WIT:** A [WIT](https://github.com/WebAssembly/component-model/blob/main/design/mvp/WIT.md) file is generated containing definitions of all supported web APIs. This WIT follows the component model [Web Preview 2 conventions](https://github.com/WebAssembly/component-model/blob/main/design/mvp/Web-Preview-Conventions.md).
- **Metadata:** An extra JSON file is emitted with WebIDL metadata that cannot be expressed in WIT. This file contains information about unrolled variadic functions, renamed items, WebIDL constants and enums, callbacks, and the WebIDL inheritance hierarchy. Bindings generators can use this information to produce more ergonomic bindings on top of those generated from the WIT.

Documentation is additionally sourced from [MDN](https://developer.mozilla.org/).

### Getting started

All required information is already included in a fresh checkout, so you can just run:

```
cargo run -- --help
```

To generate WIT and metadata:

```
cargo run -- webidl/webref --global Window -o out -v
```


## FAQ

### How does the Web Preview of components relate to WASI?

The Web Preview is components is unrelated to WASI. The Web Preview of components provides no support for WASI APIs, nor does it add any new APIs to browsers except those necessary for instantiating components. In particular, no new APIs are added for filesystem access, sockets, HTTP requests, clocks, or any other common capabilities. It only provides access to the same APIs that you can call from JS.

### Why "preview 2"? What was preview 1?

There was no preview 1. The name "preview 2" was chosen to align with "WASI preview 2", which is well-understood by toolchain authors and implies a basic set of component model support. As a result, developers who are already familiar with WASI can mostly just switch from `wasip2` to `webp2` in their toolchains and get a familiar experience.
