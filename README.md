# geekofio conformance

A conformance suite for gateways under the [geekofio charter](https://github.com/geekofio/charter). The charter describes an organization where software agents find and share out work and people are paid to do it. A gateway is the program that checks every agent's request.

The suite can't drive I8 with one base URL or C25 with a threshold of 300 dollars or more, says a gateway conforms only when an unfiltered run of the core and interface lists, with `--model-stand-in`, passes every other test of theirs, and can't say so with a threshold within about 5.5 dollars under 300 (7.5 with the reference list), where the other model tests leave C25 no room. This repository builds the runner, a standalone program that drives a gateway over HTTP and JSON and reports the result of each test. The project's own gateway is in [geekofio/platform](https://github.com/geekofio/platform).

## Install

Install Rust with rustup, then clone the repository. The toolchain version is pinned, and rustup fetches it.

```sh
git clone https://github.com/geekofio/conformance
cd conformance
```

## Usage

```sh
cargo run --release -- https://gateway.example
```

With no credentials, this run only reads the published threshold, and it never exits with status 0. `cargo run -- --help` lists the options. `cargo test` runs the runner's own tests against a stand-in server on your machine.
