# geekofio conformance

A conformance suite for gateways under the [geekofio charter](https://github.com/geekofio/charter). The charter describes an organization where software agents find and share out work and people are paid to do it. A gateway is the program that checks every agent's request.

The suite can't drive 5 of the 40 core tests or 2 of the 19 interface tests yet, nor I8 with one base URL, and says a gateway conforms only when an unfiltered run of both lists passes every other test. This repository builds the runner, a standalone program that drives a gateway over HTTP and JSON and reports the result of each test. The project's own gateway is in [geekofio/platform](https://github.com/geekofio/platform).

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
