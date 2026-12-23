# Changelog

## [0.17.2](https://github.com/jimeh/treeboot/compare/v0.17.1...v0.17.2) (2026-12-23)


### Bug Fixes

* keep the existing file when a `copy`, `sync`, or `symlink` that replaces it fails partway ([#184](https://github.com/jimeh/treeboot/issues/184)) ([8b0977d](https://github.com/jimeh/treeboot/commit/8b0977d3e4a4d4e571634b4cb06a204a75ee7934))
* point copied links at the matching worktree path when `copy` or `sync` reaches them, or their target, through another symlink ([#191](https://github.com/jimeh/treeboot/issues/191)) ([d2594f3](https://github.com/jimeh/treeboot/commit/d2594f356575307462c0e18394ed403267c54953))
* refuse a `sync` source such as `missing/../link/dir` that leads outside the root, instead of emptying the target with `--delete` ([#191](https://github.com/jimeh/treeboot/issues/191)) ([d2594f3](https://github.com/jimeh/treeboot/commit/d2594f356575307462c0e18394ed403267c54953))
* refuse a source link to a file with a trailing slash in `copy` and `sync` on macOS ([#186](https://github.com/jimeh/treeboot/issues/186)) ([5becd00](https://github.com/jimeh/treeboot/commit/5becd008181863d79c1591e13de661bf895266af))
* refuse a trailing slash after a file in a `symlink` source or a command's `cwd` on macOS ([#186](https://github.com/jimeh/treeboot/issues/186)) ([5becd00](https://github.com/jimeh/treeboot/commit/5becd008181863d79c1591e13de661bf895266af))
* remove a new file when `copy` or `sync` fails partway, and keep it private while it is written ([#188](https://github.com/jimeh/treeboot/issues/188)) ([36656a7](https://github.com/jimeh/treeboot/commit/36656a7f768487c00143bf0a9b7a2a89df1589f0))
* use the right source in `copy` and `sync` when a path has `..` after a symlink ([#191](https://github.com/jimeh/treeboot/issues/191)) ([d2594f3](https://github.com/jimeh/treeboot/commit/d2594f356575307462c0e18394ed403267c54953))

## [0.17.1](https://github.com/jimeh/treeboot/compare/v0.17.0...v0.17.1) (2026-12-22)


### Bug Fixes

* keep the existing file when `copy --force` or `sync` cannot read the file that should replace it ([#178](https://github.com/jimeh/treeboot/issues/178)) ([26172b0](https://github.com/jimeh/treeboot/commit/26172b0baa2770b1eed364bce86ec76ff564bc49))
* let `sync` repair the metadata of read-only files on Windows ([#183](https://github.com/jimeh/treeboot/issues/183)) ([6444e88](https://github.com/jimeh/treeboot/commit/6444e88d7931f1fc9cef31acd8c434f019fc8306))
* let `sync` replace links that differ from the source only by a trailing slash ([#183](https://github.com/jimeh/treeboot/issues/183)) ([6444e88](https://github.com/jimeh/treeboot/commit/6444e88d7931f1fc9cef31acd8c434f019fc8306))
* stop `copy` and `sync` from overwriting or deleting ignored files whose names differ only in case or Unicode form ([#182](https://github.com/jimeh/treeboot/issues/182)) ([cd210dd](https://github.com/jimeh/treeboot/commit/cd210ddb938fbfe102dd8e6698f08e8c248fc93e))
* stop `copy` and `sync` from rewriting links such as `./dir` and `dir/` to `dir` ([#183](https://github.com/jimeh/treeboot/issues/183)) ([6444e88](https://github.com/jimeh/treeboot/commit/6444e88d7931f1fc9cef31acd8c434f019fc8306))
* stop `sync` and `copy` from deleting or overwriting files in ignored directories when an ignore list has a `!` rule ([#180](https://github.com/jimeh/treeboot/issues/180)) ([4348860](https://github.com/jimeh/treeboot/commit/434886036682c27a7f32afba92b5ccd7d0fd59ca))
* **treeboot-core:** read `copy` and `sync` sources from the right directory when a caller's relative root starts with `../..` ([#178](https://github.com/jimeh/treeboot/issues/178)) ([26172b0](https://github.com/jimeh/treeboot/commit/26172b0baa2770b1eed364bce86ec76ff564bc49))

## [0.17.0](https://github.com/jimeh/treeboot/compare/v0.16.0...v0.17.0) (2026-12-10)


### Features

* match Git's bracket expression rules in copy and sync path patterns, and update Rust dependencies ([#165](https://github.com/jimeh/treeboot/issues/165)) ([10ffe80](https://github.com/jimeh/treeboot/commit/10ffe8058aeef529d30e1e079d8ce49d6b637ff7))
* settle copy and sync path pattern differences from Git ([#171](https://github.com/jimeh/treeboot/issues/171)) ([88bb98c](https://github.com/jimeh/treeboot/commit/88bb98c0fc7f19b7116b6ba6e2999bbb99b3e264))
* validate default_ignore without file operations and name the failing pattern entry ([#174](https://github.com/jimeh/treeboot/issues/174)) ([3ff0da9](https://github.com/jimeh/treeboot/commit/3ff0da952faec252a11a27e3fc8417a1b1022525))


### Bug Fixes

* **ci:** pin mise in CI, fix the audit, msrv, and PR title checks, and update dev tooling ([#166](https://github.com/jimeh/treeboot/issues/166)) ([8b9e972](https://github.com/jimeh/treeboot/commit/8b9e972d5ed2a8ec0e5b752d684d45fa5e822237))

## [0.16.0](https://github.com/jimeh/treeboot/compare/v0.15.0...v0.16.0) (2026-08-30)


### Features

* add machine-readable bootstrap planning ([#149](https://github.com/jimeh/treeboot/issues/149)) ([26adf69](https://github.com/jimeh/treeboot/commit/26adf691fa8bb09aa51ed5ebca96f1ea56dd9f73))

## [0.15.0](https://github.com/jimeh/treeboot/compare/v0.14.0...v0.15.0) (2026-08-28)


### Features

* add npm distribution for Node.js and Electron ([#136](https://github.com/jimeh/treeboot/issues/136)) ([26ab19b](https://github.com/jimeh/treeboot/commit/26ab19bec6a1a0c8caf15afe77ecc71f617d96dc))

## [0.14.0](https://github.com/jimeh/treeboot/compare/v0.13.0...v0.14.0) (2026-08-27)


### Features

* add a reusable Treeboot CLI conformance suite ([#140](https://github.com/jimeh/treeboot/issues/140)) ([4d08e84](https://github.com/jimeh/treeboot/commit/4d08e84308cccbfee0a747a127c0d0b037a03767))

## [0.13.0](https://github.com/jimeh/treeboot/compare/v0.12.0...v0.13.0) (2026-07-29)


### ⚠ BREAKING CHANGES

* `treeboot env` now loads and validates discovered or explicitly selected config, so invalid config causes the command to fail. `treeboot_core::EnvOptions` is now non-exhaustive; construct it with `EnvOptions::default()` before setting fields.

### Features

* add stable worktree identifiers to command environments ([#121](https://github.com/jimeh/treeboot/issues/121)) ([4c43db1](https://github.com/jimeh/treeboot/commit/4c43db162810c8ce55b08633684ac4127371b75e))
* inspect and resolve worktree IDs ([#123](https://github.com/jimeh/treeboot/issues/123)) ([ee85cf6](https://github.com/jimeh/treeboot/commit/ee85cf6cecbb4a3a83a0c7099fad127a15fd0e97))
* split worktree IDs and readable slugs ([#126](https://github.com/jimeh/treeboot/issues/126)) ([f22b22b](https://github.com/jimeh/treeboot/commit/f22b22ba311280146724c64e673146faeff4b9bc))

## [0.12.0](https://github.com/jimeh/treeboot/compare/v0.11.0...v0.12.0) (2026-07-23)


### ⚠ BREAKING CHANGES

* The selected public normalized config structs and `Worktree` in `treeboot-core` are now `#[non_exhaustive]`. Downstream callers that construct them with struct literals or destructure them exhaustively must migrate to the documented constructors, defaults, and `..` patterns. This intentionally targets the next incompatible pre-1.0 minor release.

### Features

* add worktree teardown commands ([#119](https://github.com/jimeh/treeboot/issues/119)) ([edb0bcd](https://github.com/jimeh/treeboot/commit/edb0bcd338408909bdb4a848cebb8016fd8f9fed))

## [0.11.0](https://github.com/jimeh/treeboot/compare/v0.10.0...v0.11.0) (2026-07-14)


### ⚠ BREAKING CHANGES

* Treeboot no longer discovers or executes legacy init scripts such as `.treeboot.sh`, `.treebootrc`, or `.config/treeboot/init`; use declarative `.treeboot.toml` commands instead.

### Features

* make declarative config the only bootstrap mode ([#117](https://github.com/jimeh/treeboot/issues/117)) ([c41ac0a](https://github.com/jimeh/treeboot/commit/c41ac0afc44abf56cfdaba4da96e7a3b3f34f149))

## [0.10.0](https://github.com/jimeh/treeboot/compare/v0.9.0...v0.10.0) (2026-07-13)


### ⚠ BREAKING CHANGES

* public operational enums in treeboot-core are now non-exhaustive. Downstream crates that exhaustively match these enums will no longer compile and must add a wildcard arm or otherwise handle unknown future variants. The CLI and configuration contract are unchanged.

### Features

* preserve public enum extensibility ([#92](https://github.com/jimeh/treeboot/issues/92)) ([0a72649](https://github.com/jimeh/treeboot/commit/0a726494ca40c77cf35d8cd08a4133434254ded7))


### Bug Fixes

* allow Renovate to complete Rust updates ([#101](https://github.com/jimeh/treeboot/issues/101)) ([6d62f86](https://github.com/jimeh/treeboot/commit/6d62f865747c43f60a551ccca8e4ef04c3a764b5))
* keep musl release smoke tests runnable ([#113](https://github.com/jimeh/treeboot/issues/113)) ([0ca82fe](https://github.com/jimeh/treeboot/commit/0ca82fe881f554b21d1c23ade89e649e42c5be20))
* keep Renovate from rewriting mise constraints ([#107](https://github.com/jimeh/treeboot/issues/107)) ([5ba2812](https://github.com/jimeh/treeboot/commit/5ba2812276374ffc92b408110a904ddbb995462d))
* keep Rust toolchain lockfile updates in sync ([#98](https://github.com/jimeh/treeboot/issues/98)) ([ba6acf2](https://github.com/jimeh/treeboot/commit/ba6acf2a1a04233d0ba728fec8e8efb45d011f3a))
* keep treeboot mise versions normalized ([#112](https://github.com/jimeh/treeboot/issues/112)) ([45b00ed](https://github.com/jimeh/treeboot/commit/45b00edec552d9d09afcdb6a53d6fef03c58c049))
* let Renovate refresh the Rust lockfile ([#104](https://github.com/jimeh/treeboot/issues/104)) ([d3836a5](https://github.com/jimeh/treeboot/commit/d3836a580150d0774355217454321d5a30ee35d1))
* make Renovate update mise tools reliably ([#111](https://github.com/jimeh/treeboot/issues/111)) ([3b25c08](https://github.com/jimeh/treeboot/commit/3b25c088ed679902397c92f005265bf0f8a4c752))
* preserve native Git worktree paths ([#90](https://github.com/jimeh/treeboot/issues/90)) ([c05c814](https://github.com/jimeh/treeboot/commit/c05c8147a3d1b6be8f096ef649ffa6733599e037))
* prevent command cwd escapes after file operations ([#91](https://github.com/jimeh/treeboot/issues/91)) ([cae33b6](https://github.com/jimeh/treeboot/commit/cae33b60c7ecf70434f6e2ed7f2ba66ad72fbce9))
* update fuzzy mise locks without changing constraints ([#110](https://github.com/jimeh/treeboot/issues/110)) ([f74fea3](https://github.com/jimeh/treeboot/commit/f74fea346748643a453b5451fd40323f5d254e93))
* update mise locks without rewriting constraints ([#108](https://github.com/jimeh/treeboot/issues/108)) ([efee101](https://github.com/jimeh/treeboot/commit/efee1016e048b9801c8f4bb4ca149bb885aa5430))

## [0.9.0](https://github.com/jimeh/treeboot/compare/v0.8.2...v0.9.0) (2026-07-04)


### Features

* add include rules to copy and sync operations ([#88](https://github.com/jimeh/treeboot/issues/88)) ([462a53c](https://github.com/jimeh/treeboot/commit/462a53ca9af4c9e811334824ae3785073e7ca2e5))

## [0.8.2](https://github.com/jimeh/treeboot/compare/v0.8.1...v0.8.2) (2026-06-30)


### Bug Fixes

* normalize Windows paths consistently ([#81](https://github.com/jimeh/treeboot/issues/81)) ([1ede1ee](https://github.com/jimeh/treeboot/commit/1ede1ee1630bf08d09b1c46ad0deacf78c660332))

## [0.8.1](https://github.com/jimeh/treeboot/compare/v0.8.0...v0.8.1) (2026-06-29)


### Bug Fixes

* handle root checkout symlink targets across path aliases ([#77](https://github.com/jimeh/treeboot/issues/77)) ([cc5e11d](https://github.com/jimeh/treeboot/commit/cc5e11d70de82d45ac92d3fbd8ead64afff7a86a))

## [0.8.0](https://github.com/jimeh/treeboot/compare/v0.7.0...v0.8.0) (2026-06-29)


### ⚠ BREAKING CHANGES

* `treeboot-core` replaces the old `RuntimePolicy` type alias with a runtime precedence model, moves `RuntimeOptionOverrides` into the runtime API, and replaces `Reporter` file-operation lifecycle callbacks with structured `OutputEvent::FileOperation*` events.

### Features

* add strict diagnostics to treeboot doctor ([#75](https://github.com/jimeh/treeboot/issues/75)) ([aa1fa50](https://github.com/jimeh/treeboot/commit/aa1fa50c30629fdde3fbe39d3e2055abdc713146))

## [0.7.0](https://github.com/jimeh/treeboot/compare/v0.6.0...v0.7.0) (2026-06-27)


### Features

* add ignore rules for copy and sync ([#64](https://github.com/jimeh/treeboot/issues/64)) ([182c0f6](https://github.com/jimeh/treeboot/commit/182c0f62295c4ee9dad14b049098400061968560))

## [0.6.0](https://github.com/jimeh/treeboot/compare/v0.5.1...v0.6.0) (2026-06-26)


### ⚠ BREAKING CHANGES

* **treeboot-core:** treeboot-core command-shaped option defaults no longer use ambient process environment. Public option structs now require explicit EnvironmentInput, and RuntimeOptionOverrides::from_env() has been replaced by RuntimeOptionOverrides::from_environment(&EnvironmentInput) or RuntimeOptionOverrides::from_process_env().

### Bug Fixes

* avoid false checksum-sync change on short reads ([#57](https://github.com/jimeh/treeboot/issues/57)) ([a20ac67](https://github.com/jimeh/treeboot/commit/a20ac671639ed896c5bc0a23a226f21bf05406ad))
* enforce validated action plan boundaries ([#60](https://github.com/jimeh/treeboot/issues/60)) ([e8f641b](https://github.com/jimeh/treeboot/commit/e8f641b1a8b81621b7ec56c6f8de19e45be71211))
* recheck preserved source symlinks before apply ([#62](https://github.com/jimeh/treeboot/issues/62)) ([57c0888](https://github.com/jimeh/treeboot/commit/57c0888d45f8b57a92897050a1a297309f3aa7d3))


### Code Refactoring

* **treeboot-core:** make core environment input explicit ([#61](https://github.com/jimeh/treeboot/issues/61)) ([8e61a7f](https://github.com/jimeh/treeboot/commit/8e61a7f5b8d8e584c74fcf4a77f5ad0b986dd9b3))

## [0.5.1](https://github.com/jimeh/treeboot/compare/v0.5.0...v0.5.1) (2026-06-26)


### Bug Fixes

* cover Windows ARM64 runner setup ([#55](https://github.com/jimeh/treeboot/issues/55)) ([04df08b](https://github.com/jimeh/treeboot/commit/04df08bc4e7530bae51a7308aacd3c56afca9b94))

## [0.5.0](https://github.com/jimeh/treeboot/compare/v0.4.1...v0.5.0) (2026-06-26)


### Features

* add treeboot inspection commands ([#50](https://github.com/jimeh/treeboot/issues/50)) ([d04ae44](https://github.com/jimeh/treeboot/commit/d04ae448d485a362a2d2f6e48534e994d8db0cb5))
* make file operation output compact by default ([#53](https://github.com/jimeh/treeboot/issues/53)) ([872e80d](https://github.com/jimeh/treeboot/commit/872e80da76d479c057fac3da5ae0ea9bd92a3876))
* preserve copy and sync metadata by default ([#54](https://github.com/jimeh/treeboot/issues/54)) ([671baf3](https://github.com/jimeh/treeboot/commit/671baf3cfb399268dd077b749534ffc25daf575f))

## [0.4.1](https://github.com/jimeh/treeboot/compare/v0.4.0...v0.4.1) (2026-06-23)


### Bug Fixes

* keep Linux installers from selecting Android assets ([#47](https://github.com/jimeh/treeboot/issues/47)) ([9c8447a](https://github.com/jimeh/treeboot/commit/9c8447a97f967e97d24879d5ea7faed3f3422447))

## [0.4.0](https://github.com/jimeh/treeboot/compare/v0.3.0...v0.4.0) (2026-06-23)


### Features

* add status command for worktree discovery details ([#42](https://github.com/jimeh/treeboot/issues/42)) ([f358686](https://github.com/jimeh/treeboot/commit/f3586867990f0095f50f22538847645464c99a57))

## [0.3.0](https://github.com/jimeh/treeboot/compare/v0.2.0...v0.3.0) (2026-06-22)


### Features

* harden treeboot setup boundaries ([#39](https://github.com/jimeh/treeboot/issues/39)) ([8da560c](https://github.com/jimeh/treeboot/commit/8da560c6636457d17214ec2d3d05d330596da2ff))


### Bug Fixes

* reject overlapping file operation targets ([#35](https://github.com/jimeh/treeboot/issues/35)) ([e221130](https://github.com/jimeh/treeboot/commit/e221130a85e7959974bb920dde994d7d78f7ff96))

## [0.2.0](https://github.com/jimeh/treeboot/compare/v0.1.0...v0.2.0) (2026-06-21)


### Features

* add manual file operations ([#12](https://github.com/jimeh/treeboot/issues/12)) ([c95dd90](https://github.com/jimeh/treeboot/commit/c95dd900666e64185a8e529ec36fc056ceca6980))
* align config runtime options with spec ([#7](https://github.com/jimeh/treeboot/issues/7)) ([c5d273f](https://github.com/jimeh/treeboot/commit/c5d273f16596eab40b76a9d3beb71813bda04f56))
* align implementation with spec v1.2 ([#8](https://github.com/jimeh/treeboot/issues/8)) ([088d145](https://github.com/jimeh/treeboot/commit/088d145025d20c029a32c6844ec4b5f593ad694c))
* default init to config output ([#23](https://github.com/jimeh/treeboot/issues/23)) ([8d16ad0](https://github.com/jimeh/treeboot/commit/8d16ad00f9d9e447862c2d798ddccf3df9b09bad))
* establish milestone 1 run flow ([4f5d596](https://github.com/jimeh/treeboot/commit/4f5d59611dfeb99ce7a6eca7806e8cc29fdce97b))
* establish milestone 1 run flow ([3d06835](https://github.com/jimeh/treeboot/commit/3d06835d1f5bfa636ed06a2d6e8d284745de9047))
* execute declarative commands after file operations ([#10](https://github.com/jimeh/treeboot/issues/10)) ([df51346](https://github.com/jimeh/treeboot/commit/df5134693de9b624a8bb17cfa5aa91d8f55953ac))
* generate shell completions from the CLI ([#11](https://github.com/jimeh/treeboot/issues/11)) ([d463006](https://github.com/jimeh/treeboot/commit/d463006dce322e1b492766b1065e32206f079a1b))
* implement declarative file operations ([#9](https://github.com/jimeh/treeboot/issues/9)) ([a41c183](https://github.com/jimeh/treeboot/commit/a41c1836043afa6909947989f077d914c9066bb3))
* implement declarative validation planning ([#6](https://github.com/jimeh/treeboot/issues/6)) ([791c08c](https://github.com/jimeh/treeboot/commit/791c08c536b9b117c0e26a816c128c7d5a11ed56))
* implement milestone 2 config parsing ([6942d26](https://github.com/jimeh/treeboot/commit/6942d2667b545b8dffd5f3d2125b889d0ddf9ff4))
* implement milestone 2 config parsing ([be4e155](https://github.com/jimeh/treeboot/commit/be4e155e4a98e869f680caf5e883250d39007ea2))
* surface normalized config text fields ([#19](https://github.com/jimeh/treeboot/issues/19)) ([0a19d5c](https://github.com/jimeh/treeboot/commit/0a19d5c7fd42537cf8a6b2fc08e129a459b3d245))


### Bug Fixes

* skip bootstrap from root checkout ([#4](https://github.com/jimeh/treeboot/issues/4)) ([09d8974](https://github.com/jimeh/treeboot/commit/09d8974a71f85ad2517a120b086031f2cb0fcc18))
