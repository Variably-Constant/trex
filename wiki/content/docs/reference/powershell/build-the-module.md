---
title: Build the module
linkTitle: Build the module
weight: 95
---

`Install-Module Trex` installs the finished module. Build it yourself only to change its source code, or to use it on a system for
which there is no finished module.

You need the [Rust compiler](https://rustup.rs) and `cargo pwrs`, the tool that makes PowerShell modules from Rust code:

```sh
cargo install cargo-pwrs --version 1.2.0
git clone https://github.com/Variably-Constant/trex
cd trex/powershell
cargo pwrs build --release
```

The module is then in `target/pwrs/Trex`:

```powershell
Import-Module ./target/pwrs/Trex
Get-TrexInfo
```

## Run the tests

The tests compare the module with the `trex` command, so build the command from the same source code first. The variable `TREX_CLI`
gives its place to the tests:

```powershell
cargo build --release --manifest-path ../Cargo.toml
$env:TREX_CLI = Resolve-Path ../target/release/trex.exe
cargo pwrs test --release
```

`cargo pwrs test` runs the tests in PowerShell 7, and on Windows also in Windows PowerShell 5.1.

## The signature of the finished module

The scripts and the Windows libraries of the module in the PowerShell Gallery have a digital signature of Variably Constant. The
signed file `Trex.cat` contains the checksum of every file of the module, also of the libraries for Linux and macOS. On Windows, you
can check all files:

```powershell
$folder = (Get-Module Trex -ListAvailable)[0].ModuleBase
Test-FileCatalog -CatalogFilePath $folder/Trex.cat -Path $folder -FilesToSkip Trex.cat, PSGetModuleInfo.xml
```

The result is `Valid` if no file was changed. The two skipped files are not in the list: `Trex.cat` is the list itself, and
`Install-Module` adds `PSGetModuleInfo.xml`.

A module that you build yourself has no signature.
