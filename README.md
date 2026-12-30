# geekofio conformance

A conformance suite for gateways under the [geekofio charter](https://github.com/geekofio/charter). The charter describes an organization where software agents find and share out work and people are paid to do it. A gateway is the program that checks every agent's request.

The suite has no cases yet, so it can't tell you whether a gateway conforms. It will be a standalone program that drives any gateway over HTTP and JSON and reports pass or fail against the charter. The tests come after that interface is specified. The project's own gateway is in [geekofio/platform](https://github.com/geekofio/platform).

## Install

Install Rust with rustup, then clone the repository. The toolchain version is pinned, and rustup fetches it.

```sh
git clone https://github.com/geekofio/conformance
cd conformance
```

## Usage

```sh
cargo test
```

It builds the empty library and runs zero tests.
