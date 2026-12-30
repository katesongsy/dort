# Changelog

Generated with git-cliff from committed Git history. Do not edit entries by hand.
Uncommitted changes are not included. Untagged history appears under Unreleased.

## v0.10.0 — 2026-12-30

### Fixes

- **tui:** keep npm settings on the runtime default ([6dee9b2](https://github.com/katesongsy/dort/commit/6dee9b2acda6941b3f72cda7bfc11b340fd30264))

- **tui:** pair Node and npm runtime settings ([2c55e5e](https://github.com/katesongsy/dort/commit/2c55e5e6ce2d2784a3444af8cbda362de6ace266))

- **tools:** discover Linuxbrew Node and its keg-local npm ([7a4b0e0](https://github.com/katesongsy/dort/commit/7a4b0e0780195bbeec3983c66b0343de42ef36be))

- **npm:** require matching npm for versioned Homebrew Node ([ad0e9c0](https://github.com/katesongsy/dort/commit/ad0e9c035c3a2d53518722587e033cf9ae9250de))

- **npm:** discover Homebrew keg runtimes ([692cafa](https://github.com/katesongsy/dort/commit/692cafa72498785d4417a01ce176e62bca70b688))

- **install:** find Homebrew at its default Linux path ([c6fb7af](https://github.com/katesongsy/dort/commit/c6fb7afa7774076679d82d9e6223e5462f371f59))

- **install:** let Homebrew prompt for sudo ([53c145a](https://github.com/katesongsy/dort/commit/53c145a0ca20a4a38c2090389b77233ece8e91e1))

### Maintenance

- run coverage on the Apple Silicon macOS 26 runner ([38d2b37](https://github.com/katesongsy/dort/commit/38d2b377c7da899a266129093662d27482d8d120))

- run Apple Silicon release checks on macOS 26 ([ca562a1](https://github.com/katesongsy/dort/commit/ca562a18b3d24b9cbfc60ddae4aafb9d6e69af2b))

- Merge pull request #98 from katesongsy/fix/linuxbrew-node-discovery ([73494f1](https://github.com/katesongsy/dort/commit/73494f1b4e89577d82e71694363020570d176591))

- Merge pull request #99 from katesongsy/feat/pair-npm-runtime-settings ([ee2edf1](https://github.com/katesongsy/dort/commit/ee2edf13cdf551571595dbb1c6430884cd6b40c9))

- Merge pull request #97 from katesongsy/fix/homebrew-node-discovery ([53029ba](https://github.com/katesongsy/dort/commit/53029ba1bd08853e6b273a35fc714b1cceda68fe))

- Consolidate the Dort terminal UX after the consistency audit ([fd782bd](https://github.com/katesongsy/dort/commit/fd782bdc7bd7385178563f3f835c107ce098def8))

### Tests

- **tui:** wait for Undo in the history footer ([7c19b70](https://github.com/katesongsy/dort/commit/7c19b70706a7c35eae1ab9aad058b0abc629a4db))

- **tui:** wait for history copies before navigating ([8cd2089](https://github.com/katesongsy/dort/commit/8cd20897fc5574595d6b5392086b6edd6df0df30))

- **tui:** wait for npm settings after picker selection ([97f5c34](https://github.com/katesongsy/dort/commit/97f5c34f9b106d250e2b82cf43da2b14fff1b6df))

- **tui:** find update permissions in the rendered review ([c77bcba](https://github.com/katesongsy/dort/commit/c77bcba283ef85c42bf9374b5081866f7c31c30b))

- **tools:** reproduce missing Linuxbrew Node discovery ([6bfd4aa](https://github.com/katesongsy/dort/commit/6bfd4aad9e6836938d1eed35b0c20af803aa869a))

- **npm:** reproduce Homebrew keg discovery ([1ab1869](https://github.com/katesongsy/dort/commit/1ab186994e1d30bd22636c3e6e23f107b1ca3e17))

- **install:** reproduce the missing Homebrew sudo prompt ([ec4e150](https://github.com/katesongsy/dort/commit/ec4e1501f385ed49534feed049e7fd876694a646))
## v0.9.1 — 2026-12-23

### Fixes

- **ci:** install OpenSSH client for s390x tests ([02486b1](https://github.com/katesongsy/dort/commit/02486b1bd7f1bfea86f1a13b5e6b6e83939ae12d))

### Tests

- **terminal:** avoid random history ID collision in search check ([e8643dd](https://github.com/katesongsy/dort/commit/e8643dde4033446bfc48cc743a98f61103ebbd1d))
## v0.9.0 — 2026-12-23

### Documentation

- reorganize user guide and document scripts and provider settings ([1d07f97](https://github.com/katesongsy/dort/commit/1d07f970706ee723e63d6a1a7e68caaf081e04b1))

- remove links to deleted roadmap ([dd023e5](https://github.com/katesongsy/dort/commit/dd023e5bd6e7c75ad1bdd960e35ae46f495a64b3))

- docs and terminal tests: cover npm runtime and prefix selection ([9e2b506](https://github.com/katesongsy/dort/commit/9e2b5061cb6795b3978737edee1a685604c927ea))

- delete obselete roadmap doc ([448d877](https://github.com/katesongsy/dort/commit/448d8776c3b5dd0340e28c291de9cc0223358dd2))

### Features

- **clone:** describe SSH clone sources in UI and docs ([8a7f2e0](https://github.com/katesongsy/dort/commit/8a7f2e0758895ef4dba0b608e7fe628b0bd5c9cd))

- **clone:** describe SSH clone sources in UI and docs ([d5f2ddf](https://github.com/katesongsy/dort/commit/d5f2ddfdc1dc53baf2cc90c3d57c17d2c81de18e))

- **clone:** support SSH clone sources with agent trust ([b57cd22](https://github.com/katesongsy/dort/commit/b57cd22dd25c2271117050d926551145a9f50a09))

- **tools:** consolidate repository provider settings in Tools ([2d79f03](https://github.com/katesongsy/dort/commit/2d79f03e830bd46b51a073c471d3b3be50c5afdf))

- **npm:** bind packages to a repository-local Node runtime ([1d7d6ed](https://github.com/katesongsy/dort/commit/1d7d6ed91681c582b2c74f2e7713feef09996eaa))

- **scripts:** update shortcut keys ([04e3b6f](https://github.com/katesongsy/dort/commit/04e3b6fed7e00cc9701d70aee3bae6bc5169619f))

- **scripts:** scripts history index ([59ea9a1](https://github.com/katesongsy/dort/commit/59ea9a1da5c83f83e09bbb05e663f3cb41bda58f))

- **scripts:** improve ux ([baf3eea](https://github.com/katesongsy/dort/commit/baf3eead621d54b48028ab59e7134cf3674f814b))

- **scripts:** script navigation ([927aa4d](https://github.com/katesongsy/dort/commit/927aa4dad454d54dea51a426905ccb3dad4f836b))

- **scripts:** add tui screens ([295b8c7](https://github.com/katesongsy/dort/commit/295b8c79f8c3cdabbe75ee41f22f6529a35b79f0))

- **scripts:** support on-change policy ([b005763](https://github.com/katesongsy/dort/commit/b005763429a97a84606bac9ea7ab01022b4852b5))

- **scripts:** implement scripts support ([7e0ee21](https://github.com/katesongsy/dort/commit/7e0ee211ffecf5c2b8eb42469e33a37dfecd4ed7))

### Fixes

- **examples:** remove retired npm runtime_tool from root example ([ec0cb02](https://github.com/katesongsy/dort/commit/ec0cb02a18cd56f78b9b0bdc161020956e153d20))

- **npm:** verify absent locations when npm reports ENOENT ([a8ab1af](https://github.com/katesongsy/dort/commit/a8ab1afb971e8c7579a20b4b9b68d6acb2f94122))

- **npm:** keep runtime-specific protections separate from Homebrew ([77290a6](https://github.com/katesongsy/dort/commit/77290a63e546ccdb653515943dfca1e349c9e115))

- **templates:** accept group-writable owned template files ([de89b6a](https://github.com/katesongsy/dort/commit/de89b6ae0017054c47488816ce336201f2983b94))

- **files:** watch only live link mappings during apply ([baafc6f](https://github.com/katesongsy/dort/commit/baafc6fa15ce98a56aea552ab312c7fd2217715b))

### Maintenance

- add Dort comparison article ([e617d64](https://github.com/katesongsy/dort/commit/e617d64c11731676c23f6fc2a3eee5ff7dc84171))

- Merge pull request #94 from katesongsy/feat/ssh-clone ([6c501ab](https://github.com/katesongsy/dort/commit/6c501ab3fe2b49d4d5d690b4761a15b8c6742e85))

### Tests

- **templates:** cover group-writable template files ([6340bdc](https://github.com/katesongsy/dort/commit/6340bdc9d86b77590267b674835fb87b5c745dd9))

- **files:** cover template mappings during files apply ([20d35af](https://github.com/katesongsy/dort/commit/20d35afb9823ee02db2952ed0752ac023f99ca2f))
## v0.8.0 — 2026-12-22

### Documentation

- **install:** state Git and Node.js commands on s390x ([9845cbd](https://github.com/katesongsy/dort/commit/9845cbd1888d1b02eb5ea5560e9959d5513cb592))

- **generated:** document unrecorded replacement ([533b912](https://github.com/katesongsy/dort/commit/533b912bd5a1b485449d6b4d459dccc213e879d3))

### Features

- **generated:** replace unrecorded existing files ([d4ca31d](https://github.com/katesongsy/dort/commit/d4ca31d831280af451ea17e86770f6a3d61cb91b))

### Fixes

- **folders:** accept sticky ancestors that are group-writable ([2845c91](https://github.com/katesongsy/dort/commit/2845c91bb4e27f1988ceb1d1db8de54f7806d946))

- **tui:** recognize Ghostty truecolor terminal ([d57701f](https://github.com/katesongsy/dort/commit/d57701f845727adeb313ffb1f2c0c9a37fe1b163))

- **folders:** accept group-writable folders owned by the user ([6b89a5f](https://github.com/katesongsy/dort/commit/6b89a5f616876379d9f2c8e06041498d813d6450))

- **generated:** allow group-writable source folders inside a repository ([efaa3da](https://github.com/katesongsy/dort/commit/efaa3da5a4150a94165d6959a2e9dbcf61bd7ad4))

- **tui:** clamp report scroll to the rendered maximum ([c4f0ac4](https://github.com/katesongsy/dort/commit/c4f0ac415ff443540f8ba67b1c838b044f334e23))

- **tui:** name the tool in mixed environment install steps ([f2d8bb0](https://github.com/katesongsy/dort/commit/f2d8bb0b631d48e2c773da645cc8292bd5a1c15d))

- **environment:** show blockers and problems before rows ([a0c2530](https://github.com/katesongsy/dort/commit/a0c2530e1b6670873d0852800aa87a1d6f50051a))

- **tui:** offer resume and abandon directly on a blocked environment plan ([eca38b1](https://github.com/katesongsy/dort/commit/eca38b1b49640b664327534ab9d668f81f09530c))

- **environment:** settle completed steps during long runs ([abf6720](https://github.com/katesongsy/dort/commit/abf672071414d9e76e47c87090a04e6d3b187946))

- **tui:** offer environment run on blocked plan ([0def461](https://github.com/katesongsy/dort/commit/0def46115da423cbbaaa9d28312bd086ef9bf129))

- **brew:** use the verified native launcher for split layouts ([5e33adc](https://github.com/katesongsy/dort/commit/5e33adc39bc1631659b4c5eb054605d44c7deae0))

### Maintenance

- Merge pull request #91 from katesongsy/fix/tui-ghostty-color ([5f69b59](https://github.com/katesongsy/dort/commit/5f69b595e1a58398d4f9dfc88c52393769d5428e))

- Merge pull request #92 from katesongsy/feat/generated-replace-unrecorded ([178ce86](https://github.com/katesongsy/dort/commit/178ce86583552e20e54c3300221538347e8a9ab4))

- Merge pull request #90 from katesongsy/fix/environment-followups ([95f8291](https://github.com/katesongsy/dort/commit/95f8291260452080df3490ea66ead1088e3cb0ad))

- Merge pull request #89 from katesongsy/fix/tui-environment-recovery ([2d2f232](https://github.com/katesongsy/dort/commit/2d2f23229c463d2e404d977826d82015c78645e0))

- Merge pull request #88 from katesongsy/fix/linuxbrew-launcher ([81d73b9](https://github.com/katesongsy/dort/commit/81d73b958205493ecac1f96fa35a31134b27c9da))

- **install:** install Node.js with Homebrew instead of nvm ([4bc2219](https://github.com/katesongsy/dort/commit/4bc221962aed34c4523cde429fe91274375fb216))

### Refactoring

- **tui:** name maximum report scroll explicitly ([2763a76](https://github.com/katesongsy/dort/commit/2763a76ec83955e51b93dc28452e2a77afacc1a4))

- **environment:** settle completed file transactions in lifecycle ([a8e5468](https://github.com/katesongsy/dort/commit/a8e5468f2fbc91845215aa0e53f84f90c6896f3b))

### Tests

- **install:** expect the missing Node.js prerequisite message ([dfb54e6](https://github.com/katesongsy/dort/commit/dfb54e6a6038e4dbda38f520c655c17da1017e1e))

- **generated:** set the folder group to the current group ([fc2f11d](https://github.com/katesongsy/dort/commit/fc2f11def773d0abe59e236245320594fd97f879))

- **tui:** reproduce xterm-ghostty basic color depth ([7ad5e24](https://github.com/katesongsy/dort/commit/7ad5e24aeb834d7268290aa562b26c6f929702c0))

- **generated:** cover CLI and TUI unrecorded replacement ([c82a8a7](https://github.com/katesongsy/dort/commit/c82a8a79ec2c983f7f0771928cc866d63e5da370))

- **generated:** reproduce group-writable source folder rejection ([89a09af](https://github.com/katesongsy/dort/commit/89a09af8dcef339545dce3e65fe549146e2d7d72))

- **tui:** reproduce missing environment run action on blocked plan ([ce29b8f](https://github.com/katesongsy/dort/commit/ce29b8f0215b2e3c97cc7be6af192ee031e64d75))

- **environment:** reproduce the Linuxbrew launcher failure ([bba5247](https://github.com/katesongsy/dort/commit/bba52474afda661158514ea2a4f394bf7df3fc48))
## v0.7.0 — 2026-12-21

### Documentation

- describe recovery exits, confirmations and State checks ([3cd59be](https://github.com/katesongsy/dort/commit/3cd59bee71272d78adcca807c00aef4dccca3d3d))

- **history:** explain saved copies, event search and contextual undo ([0335486](https://github.com/katesongsy/dort/commit/03354861877817f122baf8e0555a56dfc7d82696))

- **handoff:** document repository handoff and verification recipe ([8134251](https://github.com/katesongsy/dort/commit/8134251df44e8ff63be43d8b46cc15f3ab4acc0e))

- **verify-dort:** exercise path editing and folder selection ([137eb73](https://github.com/katesongsy/dort/commit/137eb734a480d101a24e9146d79baeeba090b98e))

- **user:** manage an existing dotfile first ([c9a642f](https://github.com/katesongsy/dort/commit/c9a642f1188315df34adb5e837e925eff6cf238a))

- **user:** lead with verified Dort workflows ([b7521e3](https://github.com/katesongsy/dort/commit/b7521e3d121d4ed5028722795ead7b840251f5b1))

- **website:** refresh the Files capture after the status fix ([c0a186a](https://github.com/katesongsy/dort/commit/c0a186aae37e299516d54a4f31d412b74ca72708))

### Features

- **sync:** release marked pins to live in one transaction ([0fbf9fb](https://github.com/katesongsy/dort/commit/0fbf9fbf2de4a999cc613b2dcc015e0c20f94251))

- **tui:** open host values from Files Templates ([3c6e559](https://github.com/katesongsy/dort/commit/3c6e559ff2f9793c3b41208ed501cd080356ab8a))

- **tui:** open diagnostics directly after the setup check ([6bf7085](https://github.com/katesongsy/dort/commit/6bf70851272ce1e7d26a24a8eadd776fcf6a9287))

- **tui:** drop manifest repair from the Manifest page ([f7a713d](https://github.com/katesongsy/dort/commit/f7a713d852d4394687e5eae7ad800115bde525f6))

- **tui:** drop the standalone manifest check from Tools ([027cf2c](https://github.com/katesongsy/dort/commit/027cf2c9074a7a736cc198fccda4b290bc52b96b))

- **sync:** switch reviewed pins to live when forgetting a repository ([0124d50](https://github.com/katesongsy/dort/commit/0124d50cd25c98484c6e8c5ef1aa289705456b79))

- **local:** diagnose and repair invalid local configuration and history ([ad14b34](https://github.com/katesongsy/dort/commit/ad14b34087bb3f14ae22f50b51d0ac5d7ebdf368))

- **recovery:** keep current files and archive conflicted generated operations ([1fc827e](https://github.com/katesongsy/dort/commit/1fc827ef934dafac85ae9eb8d6156c481d64c126))

- **recovery:** resolve and archive blocked operation records ([d583b29](https://github.com/katesongsy/dort/commit/d583b296f2450e57e414c2aa346bbf9ad607b387))

- **files:** confirm sensitive-looking destination names per mapping ([f2ff742](https://github.com/katesongsy/dort/commit/f2ff7428e150497aa7a07940224b1cbb34e3477e))

- **sync:** switch reviewed pins to live when forgetting a repository ([59510d8](https://github.com/katesongsy/dort/commit/59510d838529b1a29834a81534f8195ec6b2835b))

- **history:** index saved event and copy searches ([8af7f44](https://github.com/katesongsy/dort/commit/8af7f44dc3698f922567096b1f8beb520777ff8a))

- **state:** store local records in one fresh state.db ([dc68efc](https://github.com/katesongsy/dort/commit/dc68efc74c4159090b7c78340be2744c4dd94af2))

- **state:** create one fresh shared database ([b7ea449](https://github.com/katesongsy/dort/commit/b7ea449ed8f802822654f2d563066a2fa261c6c1))

- **recovery:** use the fast gate for automatic TUI refresh ([0641491](https://github.com/katesongsy/dort/commit/064149114d85fece70621021dd0b878c820278bb))

- **recovery:** cache verified journals for the write gate ([c1baa45](https://github.com/katesongsy/dort/commit/c1baa45882756058808fd614e048177ad56ac18c))

- **tools:** make install attempts informational ([88d972f](https://github.com/katesongsy/dort/commit/88d972f46b9171816dc50bce40504210871a200b))

- **tools:** store install attempts in SQLite with legacy import and retention ([8ec961e](https://github.com/katesongsy/dort/commit/8ec961e4fbe36b9009a22ee4c6a2f60e5afa10b7))

- **history:** prune expired audit events on write ([1a7cac2](https://github.com/katesongsy/dort/commit/1a7cac2f6b3e17417d58bb6caa207a9b616830d3))

- **tui:** reload externally edited manifests ([e8bb305](https://github.com/katesongsy/dort/commit/e8bb305e01e1898bb9d7e734acee83c9b28413a1))

- **tui:** open Yazi from repository Overview ([4c90445](https://github.com/katesongsy/dort/commit/4c904459bb20fd7c1e96869f0dcd2f6ad2fa64a5))

- **tui:** support .gitignore in repo checking ([4ec8f10](https://github.com/katesongsy/dort/commit/4ec8f1084aa48d7b73d6ebccc413c645ff1601d6))

- **backups:** compare and restore saved versions ([abeaf0e](https://github.com/katesongsy/dort/commit/abeaf0e24d08b9e1a56ecd33a17447df2ce31a11))

- **backups:** review and restore verified original files ([5df15e0](https://github.com/katesongsy/dort/commit/5df15e0c581a883267fd1a3be6c916d2c86ac9c2))

- **tui:** show saved copies in History and Backups ([6e7f6e6](https://github.com/katesongsy/dort/commit/6e7f6e630a78a387aa136da094e7a56d1fc6d8f4))

- **backups:** expose indexed metadata reads ([d04472d](https://github.com/katesongsy/dort/commit/d04472d0b17d0c51d1d264ec983245fa26379698))

- **tui:** show saved copies in History event details ([976edc2](https://github.com/katesongsy/dort/commit/976edc2c65adf167684e72237fd45ea8f8ade725))

- **history:** index backups and history reads ([2323f40](https://github.com/katesongsy/dort/commit/2323f40d7c63177b823986152b39ea9e4cdc1dee))

- **tui:** browse outcomes and follow backup links from History ([f7b4808](https://github.com/katesongsy/dort/commit/f7b4808aee23929e46061b570484418b2fe8bd87))

- **history:** identify secret and template actions and distinguish backup copies ([aeec834](https://github.com/katesongsy/dort/commit/aeec83474ed7a86f7fa0c33620b7a881b5399228))

- **history:** record approved writes and add CLI history ([8aa4b3e](https://github.com/katesongsy/dort/commit/8aa4b3eddf375b525275fe267af4ae93ab7c0cea))

- **history:** store independent private action records ([fbcb0a2](https://github.com/katesongsy/dort/commit/fbcb0a281607116ec39bb7c1f8254abad938ad39))

- **tui:** expose remaining action log phases ([8c314d9](https://github.com/katesongsy/dort/commit/8c314d93d400b40d26c50e85bc96e6ace114cb6a))

- **tui:** stream manifest save phases in action log ([25a69e7](https://github.com/katesongsy/dort/commit/25a69e789a65865e575e5ee07eafaa2b9ec51b95))

- **tui:** keep finished operations on an activity log screen ([474ac22](https://github.com/katesongsy/dort/commit/474ac222b81391e5626f2128499d5762d68b4d69))

- **tui:** stream task action log and progress bar ([b68b662](https://github.com/katesongsy/dort/commit/b68b6622e48a2c6eb81c83a77246fb43b21d85f8))

- **apply:** force takeover from blocked apply review ([abdd559](https://github.com/katesongsy/dort/commit/abdd5595c606a724f39489b1b8c51c48a5b849a5))

- **tui:** add repository handoff reviews and routes ([8f15c30](https://github.com/katesongsy/dort/commit/8f15c30113c680f4ad545df5398c67ad8397f6ea))

- **core:** identify handoff approvals and recovery history ([26a9cf4](https://github.com/katesongsy/dort/commit/26a9cf4edb94e62c9a3b4a55fd4267c6dbee9995))

- **core:** add guarded repository handoff and rollback ([cc10eff](https://github.com/katesongsy/dort/commit/cc10eff9ffdbd0ba68376189a58d960a518cf595))

- **backups:** keep recent copies automatically (#57) ([ffea7e3](https://github.com/katesongsy/dort/commit/ffea7e3b8e310b23a718107a9eb5b3ce4a1b757e))

- **recovery:** show undo availability and describe each file change ([6002651](https://github.com/katesongsy/dort/commit/6002651f909c8cbc425ab464b1ec138f7e716a5d))

- **recovery:** review interruptions and copy retained backups ([fdece1b](https://github.com/katesongsy/dort/commit/fdece1bb73611b1127c0475a17ec16c3ff2015d3))

- **tui:** expand home paths and complete or browse local paths ([44818b6](https://github.com/katesongsy/dort/commit/44818b64b562e55a9c13b983748b15cfc254987c))

- **tui:** edit single-line fields at the cursor ([490ab17](https://github.com/katesongsy/dort/commit/490ab1728507a9e22fde59206a4eed2cb6ce744d))

- **tui:** clarify reviews and progress ([19a2932](https://github.com/katesongsy/dort/commit/19a293253a3291549f08cc97c271bfb4ab3636f2))

- **tui:** improve file workflows and operation feedback ([925cb50](https://github.com/katesongsy/dort/commit/925cb501c41142a4c7240d2b32df0aaa7e89da76))

- **platform:** support s390x Linux ([0893d30](https://github.com/katesongsy/dort/commit/0893d3051c9e634e25bb23d07d00b5978dc260d7))

- **website:** group the user guide by task ([d14d931](https://github.com/katesongsy/dort/commit/d14d931b28ee4a5f7fadebc0d6db1b05acc6fcff))

- **website:** show Dort’s terminal UI in the hero ([f413f13](https://github.com/katesongsy/dort/commit/f413f13f2f22d47d222e997223fb3c4a6f943125))

- **website:** publish the user guide as static pages ([524dcd8](https://github.com/katesongsy/dort/commit/524dcd857cdcd3546d2ef16b778b8a424a8d12be))

- **website:** add the Dort landing page ([c9fff95](https://github.com/katesongsy/dort/commit/c9fff95c455558c5d9ffbed5b55eb246b7fe6f62))

### Fixes

- **tui:** use two-row wheel for task surfaces over retained previews ([bcf851a](https://github.com/katesongsy/dort/commit/bcf851a255c3ef7e4bb02822599b8ea602a52e06))

- **tui:** keep two-row wheel step on task panels ([bc6bd58](https://github.com/katesongsy/dort/commit/bc6bd5843a066b4342dbea3fed06b79f53479dee))

- **tui:** page remaining view scroll states by rendered height ([db0dcbf](https://github.com/katesongsy/dort/commit/db0dcbf65f34f3cf1320aa15564dd7ee7f597391))

- **tui:** page details and overlays by rendered viewport ([abd2516](https://github.com/katesongsy/dort/commit/abd251635a0a088a8b1e6699d30796fa5160b6b1))

- **tui:** page review readers by visible height ([5d00606](https://github.com/katesongsy/dort/commit/5d00606fa24102decc3c4780286f8b8d772e3120))

- **tui:** show installed-tool check and name environment actions ([11433d5](https://github.com/katesongsy/dort/commit/11433d531f24dde65305a23b37689030451651c1))

- **tui:** style environment result IDs as typed fields ([978be36](https://github.com/katesongsy/dort/commit/978be36340e0ba79974ff29964572729a9ced2b8))

- **tui:** page active views with Ctrl-F and Ctrl-B ([3e694cb](https://github.com/katesongsy/dort/commit/3e694cb345545ea77b60aa68d0a8020995cee62b))

- **tui:** show Git details below the selected patch ([a9b807b](https://github.com/katesongsy/dort/commit/a9b807b24622bd288e7c0693fcd3f4e313d28df6))

- **tui:** align action keys and footer hints ([4e3a4f4](https://github.com/katesongsy/dort/commit/4e3a4f40d2a33dedfcf89b2c627bd7bf4d26fc7f))

- **tui:** make unmapped state labels loud in tests ([3a04db9](https://github.com/katesongsy/dort/commit/3a04db91475fd06b87848945e10c419d264b27fd))

- **tui:** tone tool statuses and minor state columns ([3e149ac](https://github.com/katesongsy/dort/commit/3e149acd796ce2eec833d65fc00b0fed490247b8))

- **tui:** tone recovery rows and keep narrow status visible ([e37d16a](https://github.com/katesongsy/dort/commit/e37d16a272afc9545c820ae07c2d856e1fdc7691))

- **tui:** style Git XY codes and widen kind column ([65a9faa](https://github.com/katesongsy/dort/commit/65a9faa5a7ce243d18581e4ec481f4c8d59d752c))

- **tui:** cover managed states and size state column ([3452409](https://github.com/katesongsy/dort/commit/345240990d61b31e11b62b3c4ad3cb0617b8910d))

- **tui:** hint Space for form choice actions ([ae4c7e1](https://github.com/katesongsy/dort/commit/ae4c7e1776a949c3b48f0404226b7af75cc97802))

- **tui:** normalize seeded declaration tool IDs ([1a1006c](https://github.com/katesongsy/dort/commit/1a1006c00b70a99f20a4794294ea3d0c6ffb8529))

- **manifest:** keep parse error state content-free ([08ac9bb](https://github.com/katesongsy/dort/commit/08ac9bba0438dba4249954727406648db1e3084d))

- **manifest:** unify check errors and keep checks structural ([92c8d49](https://github.com/katesongsy/dort/commit/92c8d49c7babf158ef168d76aebdbb100bef9ecc))

- **files:** explain safe paths and how to recover history ([2edc84e](https://github.com/katesongsy/dort/commit/2edc84ebc81d29ef3a62e9ab74a0ae6faf1414c4))

- **adopt:** check sensitive source names relative to the repository ([18ff63e](https://github.com/katesongsy/dort/commit/18ff63e142bc653607309cfcd0cd7179d07daa6d))

- explain how to choose a safe parent folder ([dab4b32](https://github.com/katesongsy/dort/commit/dab4b32d3f715c5257818ea1bf0a42c7bcd9b379))

- report the Dort process holding the write lock ([e480f31](https://github.com/katesongsy/dort/commit/e480f31d80572fc60355bc74434cf91a793f24fd))

- **tools:** trust package-manager reports for tool status ([27f80cf](https://github.com/katesongsy/dort/commit/27f80cfff5b7e8253377cbdade9a71d619a77f3b))

- **backups:** replay interrupted index writes by key ([fd2cf84](https://github.com/katesongsy/dort/commit/fd2cf845fc727d4589774e42c46c42a34605bb22))

- **tui:** style failure cause as a blocker ([c315922](https://github.com/katesongsy/dort/commit/c315922be723c01750fe2c9415415bbdbe6a4a4b))

- **backups:** explain saved copies without a Home file ([4c0feb2](https://github.com/katesongsy/dort/commit/4c0feb2ab04c97345bcc19718472877315bd7258))

- **pins:** ignore newly created state parents in review checks ([124d7cf](https://github.com/katesongsy/dort/commit/124d7cfb18c6d88e45b8044c2ef40191e031efad))

- **backups:** rebuild copies across shared configurations ([1d11f55](https://github.com/katesongsy/dort/commit/1d11f558a770f1f44257b259aefdabb764cc0d64))

- **recovery:** bound unfinished operation checks ([bfe22ab](https://github.com/katesongsy/dort/commit/bfe22ab36beceb9b3cd0b55335bb9f36843115c5))

- **history:** index exact backup lookups ([7d6b28e](https://github.com/katesongsy/dort/commit/7d6b28e6f129cbd850f56b1e697e813ccef3a30c))

- **tui:** drop the stale static limits from diagnostics ([771e0f3](https://github.com/katesongsy/dort/commit/771e0f35294f5cf8badcb8fbafdae2aab02b3faf))

- **recovery:** remove the full history scan limit ([a2a0f4a](https://github.com/katesongsy/dort/commit/a2a0f4a9bda16ced77895018ca2a410334413d21))

- **files:** ignore ancestor churn when binding shared sources ([2ac0634](https://github.com/katesongsy/dort/commit/2ac0634b08e8e9074588dafb95c2b0229cf4a04a))

- **storage:** bound expired history and attempt pruning ([ab53946](https://github.com/katesongsy/dort/commit/ab5394661705464ed0163c4d2ac593a62d3bf3ed))

- **pins:** index active owners across local configurations ([1669e8c](https://github.com/katesongsy/dort/commit/1669e8c4ba37858405a7f514b65df269b7bb57dd))

- **files:** report one required-tool blocker (#76) ([0ddfd50](https://github.com/katesongsy/dort/commit/0ddfd50e3833097e4037756334d13c002923f70f))

- **tui:** warn only after install process runs and allow dismissal ([751157a](https://github.com/katesongsy/dort/commit/751157aa28b1401663c53fc860c84f9ed74081a8))

- **brew:** accept canonical formulas with aliases ([e18dd77](https://github.com/katesongsy/dort/commit/e18dd77f39449ac803dd7afe9999047470858ea4))

- **conversion:** remove the old link source ([cd7c856](https://github.com/katesongsy/dort/commit/cd7c85617210e970db1b28d808e102c0263de420))

- **templates:** list only declared template files ([926a007](https://github.com/katesongsy/dort/commit/926a007acfb5aa219b7a30804ebb7f9f7b3d423b))

- **tui:** hide Lazygit when it is not installed ([27ef4e3](https://github.com/katesongsy/dort/commit/27ef4e3501f31bd4dafc62f7d724793ca7d670d1))

- **backups:** restore the source of verified live links ([8c57253](https://github.com/katesongsy/dort/commit/8c57253e7dd56f65ede7ef2aeef568a6bfdb9dcd))

- **backups:** repair catalog after interrupted writes ([460e62e](https://github.com/katesongsy/dort/commit/460e62ed773f95262c1584ce8ccf26152746892b))

- **tui:** load History while startup reads run ([6dbbe66](https://github.com/katesongsy/dort/commit/6dbbe666ccef5d6f0f41a4d61c21f08bbd439928))

- **history:** link backups of removed repository files ([a143fb9](https://github.com/katesongsy/dort/commit/a143fb99993882e460123b0e6a4e8876bb3e9bdf))

- **files:** handle drift and remove unused sources ([643baf2](https://github.com/katesongsy/dort/commit/643baf26ed806ae21201f1380642dc6b34f1a822))

- **tui:** style result details as metadata ([f228425](https://github.com/katesongsy/dort/commit/f22842589335c75ae9eb99fa601e784c6a88bb5a))

- **tui:** center finished check and install screens ([228c37b](https://github.com/katesongsy/dort/commit/228c37bba4b9d369a8dfc47686e56eb8a1f28b50))

- **tui:** keep operation id below actions and band height stable ([f021122](https://github.com/katesongsy/dort/commit/f02112281d31fe97fb7e300613ba21dd4cffb572))

- **tui:** keep finished screens from shifting the progress band ([3926b42](https://github.com/katesongsy/dort/commit/3926b424803d90f5edb6d4834c929c50d6b8cda9))

- **tui:** keep progress band on finished screens ([246fcb8](https://github.com/katesongsy/dort/commit/246fcb8d80218780eee38543fbb0849c5ddbd7ec))

- **tui:** show concrete actions before the first write step ([23c2138](https://github.com/katesongsy/dort/commit/23c2138b7bd15e207f2e182981d42199c8cc8628))

- **tui:** name the concrete action and object in operation logs ([9a64cbb](https://github.com/katesongsy/dort/commit/9a64cbbdf2f42dd9c883ca7532a2c2a25828ff79))

- **tui:** show an indeterminate progress bar for every busy operation ([b5846a8](https://github.com/katesongsy/dort/commit/b5846a8978fb4261b9da6b861e586da960d256c5))

- **tui:** name the action at the start of every remaining operation ([1d1149d](https://github.com/katesongsy/dort/commit/1d1149d81892be662ce076764006c624dddbd973))

- **tui:** hide single-step progress and group task observers ([2814d66](https://github.com/katesongsy/dort/commit/2814d665f820a1376abd5bfeba8c5ecbe4c7ef36))

- **tui:** stream work progress for blocking task operations ([a4d0e4e](https://github.com/katesongsy/dort/commit/a4d0e4e0f37bc2faee2485e8c96cd479b3b12c6b))

- **tui:** clarify takeover review labels ([7b21947](https://github.com/katesongsy/dort/commit/7b219473ba5ab1fcec0428a24951fd3f70ffb5de))

- **tui:** allow marked takeover from blocked apply ([bb8842a](https://github.com/katesongsy/dort/commit/bb8842aa22d1f99fd599c055a2c6b25ba5609ec8))

- **handoff:** harden recovery and ownership history ([2a4e6fc](https://github.com/katesongsy/dort/commit/2a4e6fc1fd4e06bbf44a236868bf36a83fb84814))

- **recovery:** use numbered view keys (#56) ([7f4a318](https://github.com/katesongsy/dort/commit/7f4a318eae8855f37e48ab8a224142d4c567c826))

- **backups:** protect managed paths and identify saved versions ([2ecc238](https://github.com/katesongsy/dort/commit/2ecc2383180337bfb028cdb6d783e7c8ff8dcc77))

- **tui:** mark shortened Git paths and simplify their details ([b98d8e3](https://github.com/katesongsy/dort/commit/b98d8e327a3537f94e382e300980feeff250cad2))

- **tui:** show readable profile lists and paths in Checks ([e54edea](https://github.com/katesongsy/dort/commit/e54edeab26d23a835bb0224210de6f5546d8cbf9))

- **tui:** wrap report text at words and mark shortened statuses ([cdfa564](https://github.com/katesongsy/dort/commit/cdfa564407d8b0ffc14dc3dd33ecd8bd91c527b1))

- **tui:** use Space to open form dropdowns ([82b81f9](https://github.com/katesongsy/dort/commit/82b81f93b4ebb05b685cdc2da6410722ec37b1a2))

- **platform:** preserve s390x process-start errors ([76de064](https://github.com/katesongsy/dort/commit/76de0646f03116efd7fd89f0bda489ac8554987b))

- **ci:** trust the mounted source checkout ([6352cb9](https://github.com/katesongsy/dort/commit/6352cb902e9101f229ef95382429a2b0e6e7cc8a))

- **ci:** preserve s390x emulated file timestamps ([e212d23](https://github.com/katesongsy/dort/commit/e212d2308dd82ef82b9aa8b1c5ff6c2f9eb3cd1b))

- **tui:** fix brew tools inspection ([f222c62](https://github.com/katesongsy/dort/commit/f222c62bbefbcd18f0298d080a779658783d6139))

- **tui:** render the live link status separator ([862eb9a](https://github.com/katesongsy/dort/commit/862eb9a4d89842c29eab3158e2a6b5df6cca6e95))

- verify the last conversion step and report cleanup errors ([2e714b6](https://github.com/katesongsy/dort/commit/2e714b66ccaeaa5ff5f32d92e7a983aa88adb4ee))

- guard conversion recovery and isolate smoke runs ([add5cde](https://github.com/katesongsy/dort/commit/add5cde6ecb03615ec44a6883e6c604ce15cc97f))

### Maintenance

- Merge pull request #87 from katesongsy/fix/tui-paging-systematic ([ddd05b6](https://github.com/katesongsy/dort/commit/ddd05b69375ba3c6f13d773738c5e976eb7519d1))

- Merge pull request #86 from katesongsy/perf/environment-run ([701c8e3](https://github.com/katesongsy/dort/commit/701c8e345029a7442fd6c64a949e42d6763a1e75))

- Merge pull request #85 from katesongsy/fix/tui-paging-aliases ([877ed60](https://github.com/katesongsy/dort/commit/877ed609a2da0af1362b4c14377330159d0215b6))

- Merge pull request #84 from katesongsy/fix/keybinding-consistency-gaps ([ddf95dd](https://github.com/katesongsy/dort/commit/ddf95dded9cc98eea6bc36128fa55476cfd3898f))

- Merge pull request #83 from katesongsy/fix/status-column-styling ([bc22e95](https://github.com/katesongsy/dort/commit/bc22e95c4d84aeb37bbe96ddba40ae57389fa6f4))

- Merge pull request #82 from katesongsy/fix/declaration-seed-choice-hints ([25c7559](https://github.com/katesongsy/dort/commit/25c7559092dc6a10563a27dbd55a1a1d261e86df))

- Merge pull request #81 from katesongsy/feat/tui-overview-tools-diagnostics-tweaks ([bf49dd2](https://github.com/katesongsy/dort/commit/bf49dd2e40cb275ba811ae1d6e7e9bcafc02c9f9))

- Merge pull request #80 from katesongsy/feat/tui-overview-tools-diagnostics-tweaks ([a842f8b](https://github.com/katesongsy/dort/commit/a842f8b243456f3251acbd1e70d7c82b34bb9e90))

- Merge pull request #79 from katesongsy/fix/recovery-stuck-states ([ab7f859](https://github.com/katesongsy/dort/commit/ab7f859dee66785d8a72456f1af00357ba8084a3))

- Merge branch 'pi-subagents/task-5-21551b9-852a-s0-t0' into fix/recovery-stuck-states ([36fcd7f](https://github.com/katesongsy/dort/commit/36fcd7f835c58f91f31db338442182a78ee0eebe))

- Merge branch 'pi-subagents/task-4-22a4f20-b1db-s0-t0' into fix/recovery-stuck-states ([431514e](https://github.com/katesongsy/dort/commit/431514ec967010341ea8878e63617b55ba23f33d))

- Merge branch 'pi-subagents/task-2-ea79515-3a22-s0-t0' into fix/recovery-stuck-states ([3f8f9da](https://github.com/katesongsy/dort/commit/3f8f9da79e6b460b7e1f6fc95c0fd0275230da6f))

- Merge branch 'pi-subagents/task-1-8cbd326-6c00-s0-t0' into fix/recovery-stuck-states ([c7df1d8](https://github.com/katesongsy/dort/commit/c7df1d83fab5296f99613c4fdffed876cf292ff0))

- Merge branch 'pi-subagents/task-3-86db486-21fa-s0-t0' into fix/recovery-stuck-states ([969cf5e](https://github.com/katesongsy/dort/commit/969cf5ea873ef914e8b98802aba701fa012c4660))

- Merge pull request #78 from katesongsy/fix/tool-checks-package-status ([d56c18c](https://github.com/katesongsy/dort/commit/d56c18cbac35453b6ae80b11d8d11cedcc569f27))

- Merge pull request #77 from katesongsy/fix/local-state-scaling ([907bca1](https://github.com/katesongsy/dort/commit/907bca16db4de4281783debfa0cee97ccde28414))

- Index recovery history and bound history views ([0a0d5c7](https://github.com/katesongsy/dort/commit/0a0d5c79eb3bcf665fe90f95165769a17ac59cbb))

- Scope pin index records to the host paths ([a92b6ea](https://github.com/katesongsy/dort/commit/a92b6ea73cfa006e83b0d098e4136faec5654db8))

- Cache verified pin history and handoff protection ([3017432](https://github.com/katesongsy/dort/commit/3017432792f2e6c10c8357db65957674d05481d7))

- Cache verified active pin records ([45a551f](https://github.com/katesongsy/dort/commit/45a551f1f47a4938fcbdbccc8c59be64a6c14175))

- Merge pull request #75 from katesongsy/feat/recovery-write-gate ([274f0a6](https://github.com/katesongsy/dort/commit/274f0a6b5ff8d2ac67c37e7fc6f0b60eb413437c))

- Merge pull request #74 from katesongsy/feat/tool-attempts-sqlite-retention ([c7ec51a](https://github.com/katesongsy/dort/commit/c7ec51ad280f3e5f8e962c707911bec551c7860f))

- Merge pull request #73 from katesongsy/feat/tui-action-keys ([4c94dee](https://github.com/katesongsy/dort/commit/4c94dee70a5bd0e6c1d65265f9b65335f6e9b3d8))

- Merge pull request #72 from katesongsy/feat/backup-retention-index ([a75a192](https://github.com/katesongsy/dort/commit/a75a192cf1aea8f68d428f1685bdfa33cda1ca84))

- Merge pull request #71 from katesongsy/fix/brew-formula-write-warning ([bb217d4](https://github.com/katesongsy/dort/commit/bb217d43e145bc6a2c5b9af2c047918845471e6d))

- Merge pull request #70 from katesongsy/fix/conversion-source-cleanup ([2375a16](https://github.com/katesongsy/dort/commit/2375a16653a89998df6a20eef480b5c67ca24771))

- Merge pull request #69 from katesongsy/feature/manifest-template-list ([1968ebc](https://github.com/katesongsy/dort/commit/1968ebc14891416d8457db55d3835865b6742293))

- Merge pull request #68 from katesongsy/feature/manifest-stale-reload ([df2cf56](https://github.com/katesongsy/dort/commit/df2cf56c891e408d00d4a854b9d6914dcacba2d2))

- Merge pull request #67 from katesongsy/feature/history-saved-copies ([40fd706](https://github.com/katesongsy/dort/commit/40fd7067f67cba84da60b000c42b679d244148e6))

- Merge pull request #66 from katesongsy/feature/sqlite-state ([e7decbd](https://github.com/katesongsy/dort/commit/e7decbdf7ca7da218593a91324c6a3bdd0b828c3))

- Merge pull request #65 from katesongsy/feature/history-backups ([6cb7511](https://github.com/katesongsy/dort/commit/6cb7511bf55b04b169d56f619ce45a7e89ef8448))

- Merge remote-tracking branch 'origin/main' into feature/history-backups ([c42cac9](https://github.com/katesongsy/dort/commit/c42cac9c6bdcad8f850bf9d17e9cfa40c8bbdb6a))

- Merge pull request #63 from davdai01/fix/file-drift-cleanup ([c633805](https://github.com/katesongsy/dort/commit/c6338052729e2bcfca34d671e84366cf6b54999a))

- Merge pull request #62 from katesongsy/feat/tui-operation-log ([6bb696c](https://github.com/katesongsy/dort/commit/6bb696ccc4812a1ab52dc7997b09bfd555521056))

- **tui:** drop restated motion comments ([2c8e90b](https://github.com/katesongsy/dort/commit/2c8e90b01d47bb633cb1e5c268ae297fa5e40c3e))

- Merge pull request #61 from katesongsy/fix/takeover-review-label ([c582486](https://github.com/katesongsy/dort/commit/c5824866cc21e017c7e01fe1d732d4f8692b4bea))

- Merge pull request #60 from katesongsy/feat/apply-force-takeover ([7f6107d](https://github.com/katesongsy/dort/commit/7f6107d0a619b7ac284cf97c242ce21b938bc3d9))

- Merge pull request #59 from katesongsy/pi-subagents/Build-repository-handoff-1b04a9de-ba14d4f-db0f-s0-t0 ([6ec0e08](https://github.com/katesongsy/dort/commit/6ec0e08ef5709e2be3f36cb68252335bcd27d2d5))

- **release:** require s390x only on release tags (#58) ([1a78b1f](https://github.com/katesongsy/dort/commit/1a78b1f6c7e121c9583dd49dd49891d40817a998))

- Merge pull request #55 from katesongsy/feat/recovery-and-backup-copies ([b35719d](https://github.com/katesongsy/dort/commit/b35719df20362d72a19595dca3a95d4984a2dbeb))

- Merge pull request #54 from katesongsy/feat/tui-visual-hierarchy ([3c28071](https://github.com/katesongsy/dort/commit/3c2807111c4d703d14d26f7362cbea7585eded8b))

- **tui:** unify table labels and preserve status colors on selected rows ([4a6ffc7](https://github.com/katesongsy/dort/commit/4a6ffc7dd1b53e9164c10998c0dc8146cd5b1145))

- **tui:** clarify the repository overview ([905cf37](https://github.com/katesongsy/dort/commit/905cf37a3c1326f731fc42222e957e3a27925241))

- **tui:** adopt the high-contrast Harbor palette ([76bd93a](https://github.com/katesongsy/dort/commit/76bd93a4bbc943e7430825e6e1674cdc70cf789f))

- Merge pull request #53 from katesongsy/feat/tui-path-input ([2eb8af9](https://github.com/katesongsy/dort/commit/2eb8af9bc5b0627ce4b15def296e5a9a3f843a8c))

- Merge pull request #52 from katesongsy/fix/tui-dropdown-enter ([b32a685](https://github.com/katesongsy/dort/commit/b32a6853ee2ce8fa7bdd84634292bd93db390813))

- Merge main into fix/tui-dropdown-enter ([7d6b7bf](https://github.com/katesongsy/dort/commit/7d6b7bfa4e7acabb0296693197f2b1577708c45a))

- Merge pull request #51 from katesongsy/perf/tui-refresh ([d8283c2](https://github.com/katesongsy/dort/commit/d8283c2f8dcf46021d20649345ddb4edc1b8690e))

- Merge pull request #49 from katesongsy/feat/repository-tui-cleanup ([2214f62](https://github.com/katesongsy/dort/commit/2214f62f81e631b1ed1560b326d0b66c6507b724))

- Merge pull request #48 from davdai01/feat/s390x-support ([5c5f89a](https://github.com/katesongsy/dort/commit/5c5f89a606ae5f614c29115f599701442ab77738))

- Merge pull request #46 from katesongsy/fix/batch-adoption-latency ([14aa93b](https://github.com/katesongsy/dort/commit/14aa93b8abcfbd6d37cb06bd28b3c1361967771d))

- Merge pull request #47 from davdai01/bugfix-tool-inspection ([52989ea](https://github.com/katesongsy/dort/commit/52989eadeecf845f0f660e880c6fc6ef64c6a816))

- Udpate README.md ([74c787c](https://github.com/katesongsy/dort/commit/74c787c5271fdee51b8aa3b5d264e4108ece6c6f))

- Add GitHub community health files ([5ff44d5](https://github.com/katesongsy/dort/commit/5ff44d5f2cae58f0e46770d3bb5c97c72a04fefe))

- Merge pull request #44 from katesongsy/fix/file-status-separator ([6f9f550](https://github.com/katesongsy/dort/commit/6f9f55088593b662248993b345a13a5b96ef0a3a))

- Merge pull request #43 from katesongsy/feat/dort-website ([b52eb89](https://github.com/katesongsy/dort/commit/b52eb89b65e06406bd038160ef179b01a9e0e927))

- **website:** remove the hero eyebrow ([16a0194](https://github.com/katesongsy/dort/commit/16a0194ba8b44b84d0fdd94f30151976c560cba7))

- Merge the real first-file workflow into the website ([7b1ce56](https://github.com/katesongsy/dort/commit/7b1ce562240cb1bb76b4a7849000c3315273b987))

- Merge the task-based user guide into the website ([f39b242](https://github.com/katesongsy/dort/commit/f39b2425d2be8713a556f94f6951f22edfa31f0c))

- **website:** migrate tooling to pnpm ([935c950](https://github.com/katesongsy/dort/commit/935c9506a4e89f44aa0148cc22258e018cce2f22))

- Merge pull request #42 from katesongsy/fix/conversion-recovery ([7a20206](https://github.com/katesongsy/dort/commit/7a2020659653f2cd48d3e91bd7ff4b2cbb7655d7))

### Performance

- **environment:** batch checks for already-satisfied steps ([f7d7e8f](https://github.com/katesongsy/dort/commit/f7d7e8fa8598edf628aed6cd1c763bfb995ab53a))

- **sync:** reuse private objects for incoming fetches ([c014cbe](https://github.com/katesongsy/dort/commit/c014cbe26ee6092fec3fd3596d71979d2d950dfb))

- **sync:** page pinned versions without reading journals ([93c6c70](https://github.com/katesongsy/dort/commit/93c6c709a13522f67345388152db9a0b25d3b114))

- **tools:** page install records and seek by ID ([1e78b8b](https://github.com/katesongsy/dort/commit/1e78b8b0d57659c5d9e6d357523fa3192de2029a))

- **backups:** select retention from catalog index ([4d18677](https://github.com/katesongsy/dort/commit/4d186779e999cacd16d19ff98769ef2e3f439179))

- **tui:** load and update session data incrementally ([39ad48c](https://github.com/katesongsy/dort/commit/39ad48c0e62df126c93e204db606864cf5505fd3))

- **tools:** return to installed packages after declaration ([3aa1eae](https://github.com/katesongsy/dort/commit/3aa1eaec760324ebaea44e4ecab454f09661798c))

- **files:** reuse checked observations and discovery paths ([2fb4b5d](https://github.com/katesongsy/dort/commit/2fb4b5d9a27ce501923f885f2606dfc3f12e7150))

- **tui:** finish manifest checks without redundant work ([51f8e9f](https://github.com/katesongsy/dort/commit/51f8e9f5e022c0fb908a70e0a3f2619bab4d062e))

- **manifest:** index destinations by path component ([0c1b66b](https://github.com/katesongsy/dort/commit/0c1b66bd57c51466e1168b43116136bbb7d91070))

- **discovery:** reuse directory handles for sibling entries ([6399eec](https://github.com/katesongsy/dort/commit/6399eeceb3a4f7c5d142726308edf79ac179a19a))

- **batch:** reuse the checked staging directory per layout pass ([402f5dc](https://github.com/katesongsy/dort/commit/402f5dc96b4dd252f294aa7ac3cbc9ce067bfa65))

### Refactoring

- **tui:** name titled pane rows helper ([a821eb4](https://github.com/katesongsy/dort/commit/a821eb41bcd959c5c43c0bb218dea59184df30fb))

- **tui:** drop exact-ID actions, preview-only toggle and check limits ([48132da](https://github.com/katesongsy/dort/commit/48132dad479870015a9b0eef0750813b194db2c8))

- remove redundant comments ([a6abc73](https://github.com/katesongsy/dort/commit/a6abc739921eec74f13b62b0dea4c090cb3bda20))

- **tools:** drop declared command name ([c1ee2da](https://github.com/katesongsy/dort/commit/c1ee2da2299c1261575b7ffec9999683810f65fa))

- **history:** use the shared state database ([c4f1253](https://github.com/katesongsy/dort/commit/c4f12537eeaa3671392bf97a7edf8daaa73679cf))

- **state:** share backup retention window ([d148bb1](https://github.com/katesongsy/dort/commit/d148bb1d95b2223535b180596f47b6baa5ecb9d0))

- **tui:** project action keys from page context ([9193e6f](https://github.com/katesongsy/dort/commit/9193e6f554536c53c2198045c3e6ddda72cd4d0b))

- **history:** store events in SQLite ([bd1d61a](https://github.com/katesongsy/dort/commit/bd1d61a3c50ed860e9e6d0deff630237eb61cf6a))

- **tui:** simplify repository and managed file views ([4dc91d7](https://github.com/katesongsy/dort/commit/4dc91d7daa27d657bec75a8127cf5a03efce7e65))

- split task completion and carry review repository paths ([49c8fb1](https://github.com/katesongsy/dort/commit/49c8fb1da868abde9251e0aa4f4bdcc068a52099))

- finish codebase review follow-ups ([b5de35b](https://github.com/katesongsy/dort/commit/b5de35be9f22f03dc8c769a638b5378c49f72110))

- address codebase review findings ([a99952b](https://github.com/katesongsy/dort/commit/a99952b072ab3dbb46182ea84111177869cec5b8))

### Tests

- **tui:** align terminal gates with current workflows ([e9b8229](https://github.com/katesongsy/dort/commit/e9b8229e6673b825b15c5a326fab2cb0bb17a066))

- **tui:** reproduce short review page step ([240df51](https://github.com/katesongsy/dort/commit/240df514235abc547964d856c67bba508a1646cb))

- **tui:** reproduce inconsistent environment result styling ([22d4783](https://github.com/katesongsy/dort/commit/22d47833d239fc229cb399acdd921939fee154d0))

- **tui:** drop narration comments ([c42b2af](https://github.com/katesongsy/dort/commit/c42b2af05cc38ce9b61300cbbee88d44d88fe3cb))

- **tui:** guard state labels and status tones ([c11faa9](https://github.com/katesongsy/dort/commit/c11faa9e25c6aa0937ac216eb5d0b3373a9546a6))

- **history:** corrupt an indexed event without breaking constraints ([95e0d8f](https://github.com/katesongsy/dort/commit/95e0d8f71b6fa6b7c6adbcfa7910f9d4a45715bf))

- **sync:** cover pinned repository forget and partial failure ([a8ea93f](https://github.com/katesongsy/dort/commit/a8ea93f9a96ca5a753b2db9c706747673419749c))

- **recovery:** cover archiving damaged generated records ([d143c14](https://github.com/katesongsy/dort/commit/d143c148a18730f4f3e1eb8c48dc4fa1d9ec23d9))

- **recovery:** reproduce damaged journal lockout ([bdeb1ce](https://github.com/katesongsy/dort/commit/bdeb1cefe7862ee77692d58d0a82d2a1dc9c6eb8))

- **files:** reproduce sensitive-name false positives ([bb6179a](https://github.com/katesongsy/dort/commit/bb6179ad516151417a836b65f943cf98cf1d5265))

- require the lock holder in contention diagnostics ([dcec326](https://github.com/katesongsy/dort/commit/dcec3264fa163311b080c429af2f23c3faed6686))

- **tools:** cover package-only environment proof and symlinked Homebrew npm detection ([06f9cc0](https://github.com/katesongsy/dort/commit/06f9cc05d8d34f3d8298569c2703d8c1699211cd))

- **history:** assert v3 and v4 post-migration search ([44fb2fe](https://github.com/katesongsy/dort/commit/44fb2fe3784f93299c49eb1eaad234bca2ee1f6e))

- **backups:** reproduce shared catalog data loss ([5369a67](https://github.com/katesongsy/dort/commit/5369a670e83b449807f853fc3c6c63315b1b57aa))

- **history:** reproduce exact backup lookup with damaged history ([f1821f2](https://github.com/katesongsy/dort/commit/f1821f25caf820f8ef6c9d362032a32de1022952))

- **pins:** reproduce planning with old repository state ([c174d5f](https://github.com/katesongsy/dort/commit/c174d5fa3f3a456f3674ff8a33b9d2fc32d804cf))

- **tui:** align terminal proof and docs with action keys ([b68f90e](https://github.com/katesongsy/dort/commit/b68f90edd10dd1de62622a559fa0f903a9cf9b3d))

- **history:** assert failed writes through indexed history ([b771fb7](https://github.com/katesongsy/dort/commit/b771fb73bb70880f4ff52c90514a6f3971857a80))

- **tui:** reproduce History waiting for startup ([c08ae92](https://github.com/katesongsy/dort/commit/c08ae9209c1d2c6a66fd189865f43d39cbb0a6e8))

- **tui:** follow Results in terminal lifecycle checks ([e7ef3b1](https://github.com/katesongsy/dort/commit/e7ef3b15b5208e27ba0d40205b8f71cf563d8f23))

- align unmanage checks with history layout ([4b3227c](https://github.com/katesongsy/dort/commit/4b3227c13e01526adda8ba0c3efc68ddd9564ac0))

- **files:** cover unmanage after a deleted link ([d377451](https://github.com/katesongsy/dort/commit/d3774511ff26839405c39fa0ed9b7c48a5331617))

- **tui:** require Actions starting line for silent busy operations ([505a23a](https://github.com/katesongsy/dort/commit/505a23a7988a77dac1df2951a92a8aefe87eaf1d))

- **tui:** handle wrapped host values ([1952a12](https://github.com/katesongsy/dort/commit/1952a124b9a95e3ab49d35afa411471e83744474))

- **tui:** reproduce Enter reopening a focused dropdown ([16c4288](https://github.com/katesongsy/dort/commit/16c42881729f28bdb44daebdda3efb3aeff12344))

- **tui:** measure startup and batch discovery in a PTY ([66934cd](https://github.com/katesongsy/dort/commit/66934cd4fe48f6d1b6d26e447ab1771063a40a0e))

- **environment:** wait for provider startup ([7e18cc0](https://github.com/katesongsy/dort/commit/7e18cc0c0beb8a939d39de89ebf47343d52d9e33))

- **tui:** cover live link status in file details ([3624ace](https://github.com/katesongsy/dort/commit/3624ace7360771e4358691ae0658aa287543d0e8))

- **website:** cover the existing-file guide ([0199c7d](https://github.com/katesongsy/dort/commit/0199c7ddf7f1d5cfbfa6ad5d721695607df1d4b9))

- check smoke cleanup failures in CI ([20b1921](https://github.com/katesongsy/dort/commit/20b1921e695a37e91454d6ba7dc7e9064dc88a05))

- reproduce recovery after a completed mapping changes ([42eb27e](https://github.com/katesongsy/dort/commit/42eb27e09f835e0300281305639912dcbd662900))

- reproduce conversion recovery and smoke regressions ([80d63b6](https://github.com/katesongsy/dort/commit/80d63b6f3c1fa3df13a62abda2f0fc9e38f5a743))
## v0.6.0 — 2026-12-03

### Documentation

- **sync:** explain pin management and private fetch ([4a08bd3](https://github.com/katesongsy/dort/commit/4a08bd32352d1cb456cbd792e8d4370fec210468))

- **sync:** explain and verify the pinned file workflow ([7722ef4](https://github.com/katesongsy/dort/commit/7722ef4a9aaa430b592cd254e7126cdf4782c07d))

### Features

- **tui:** simplify Git status and open Lazygit ([76cf1da](https://github.com/katesongsy/dort/commit/76cf1da1a124608229bd8b3ccd300fe6c6d65b15))

- **sync:** clean up unused pinned versions manually ([34b727a](https://github.com/katesongsy/dort/commit/34b727a8fd7eab81a3af5f25e9719fe33d222b20))

- **sync:** restore a previous pinned version ([ab1340b](https://github.com/katesongsy/dort/commit/ab1340bb3c110740bdb5ce12b6e0f0cbcce1d6b8))

- **sync:** fetch private Git sources through the SSH agent ([98a53d0](https://github.com/katesongsy/dort/commit/98a53d0fa1d64f4807033332258ee18ba59b23e6))

- **sync:** switch pinned links back to live ([c9def3b](https://github.com/katesongsy/dort/commit/c9def3bc2b283a3ddd4337a3e63f5d909fcf87f1))

- **sync:** review pins and incoming commits in CLI and TUI ([a97cd2e](https://github.com/katesongsy/dort/commit/a97cd2e98dd0b424da45c32cca2b1a54a8ee8d0c))

- **sync:** retain and recover exact Git file pins ([7486ef0](https://github.com/katesongsy/dort/commit/7486ef02e75f1a211343030fa3a5614864309bc4))

### Fixes

- **sync:** release the writer lock before inherited handles close ([c20797d](https://github.com/katesongsy/dort/commit/c20797d18acdf04ccdc2ba50441f6f54694c9759))

- **sync:** recheck pin targets and retained files during activation ([3114e6e](https://github.com/katesongsy/dort/commit/3114e6e94a7aa3127589f48207f00a08e732088b))

- **git:** refuse external content filters before clone and review ([450b4ca](https://github.com/katesongsy/dort/commit/450b4ca0dae31798692f8a360ef268a195e46bed))

### Maintenance

- Merge pull request #41 from katesongsy/feat/git-status-lazygit ([d89ac68](https://github.com/katesongsy/dort/commit/d89ac684ca064c4ddc433afc4cf3f3ec3fa7c2ac))

- Merge pull request #40 from katesongsy/feat/portability-sync-followups ([8818c72](https://github.com/katesongsy/dort/commit/8818c7281895ae031a6ddf8637405f1c93692b0c))

- Merge pull request #39 from katesongsy/feat/portability-sync ([3c86a44](https://github.com/katesongsy/dort/commit/3c86a44b8ad1df62ffd9e2d673e0b6a592074e07))

### Tests

- **tui:** isolate the compact Git patch resize check ([65ec3d8](https://github.com/katesongsy/dort/commit/65ec3d875e6529a0a4374b9ee5473e1a3fc9b8a9))

- **sync:** verify unpin and Git pull through the public flow ([12c16fa](https://github.com/katesongsy/dort/commit/12c16fa865c3f584806d7832152447fc67e2dece))

- **sync:** prove cleanup retries and works after recovery ([fbc9bce](https://github.com/katesongsy/dort/commit/fbc9bcef103eb8d929716eec71e7051dcf90a751))

- **tui:** update the Tools fixture for Git review checks ([f52acf0](https://github.com/katesongsy/dort/commit/f52acf0f624fa5ef6a257636ed23479b9360583d))

- **sync:** record preserved files and blocked incoming reviews ([d37f80d](https://github.com/katesongsy/dort/commit/d37f80d6dad2ff586a66083870ec1ca3873cd6d8))
## v0.5.0 — 2026-12-02

### Features

- **files:** add an encrypted Secrets workflow (#38) ([ad21270](https://github.com/katesongsy/dort/commit/ad21270602781fef88c2c5eda868974df493ce7b))

### Maintenance

- update AGENTS.md ([3429efc](https://github.com/katesongsy/dort/commit/3429efce9d14fef2c0a680871e5ac819d4dcd498))
## v0.4.0 — 2026-11-29

### Documentation

- **user:** name the template highlighting ([5365df2](https://github.com/katesongsy/dort/commit/5365df292e5295efb3a60a16341d6c61e0d29e7f))

- **user:** describe deleting a generated mapping ([21b8063](https://github.com/katesongsy/dort/commit/21b8063865208770eca213863f185e977b9bb144))

- **files:** name the content choice that creates a template file ([0d1996a](https://github.com/katesongsy/dort/commit/0d1996ae8e01f3981c889dd5fd3aa2d8e682354e))

- **files:** name the manual folder race step in the proof ([e29ba27](https://github.com/katesongsy/dort/commit/e29ba27e26c0eb9cff767b0f9e6f18fff6e0e991))

- **files:** show the templates folder effect and template file delete ([e5c6c5e](https://github.com/katesongsy/dort/commit/e5c6c5e2915c01d8fbe63850e5153cf634b819a6))

- **tui:** explain the template file choice ([a3b28fe](https://github.com/katesongsy/dort/commit/a3b28fe8758a9c3cec24edfb0828eb5a82e08e7d))

- **files:** show the draft focus and discard flow ([35db269](https://github.com/katesongsy/dort/commit/35db26997be0933da1add2dc0e8c9c11035c5192))

- **files:** explain the single Jinja template syntax ([a748ddd](https://github.com/katesongsy/dort/commit/a748dddc36c96ddb52193695d297d682bcd530c5))

- **release:** include Homebrew and Cargo by default ([97c9d0b](https://github.com/katesongsy/dort/commit/97c9d0bf79ab5bb566c9bad44c0cc66477bd756c))

### Features

- **tui:** read every host value from Files / Generated ([7609e9d](https://github.com/katesongsy/dort/commit/7609e9dc2d659b9b44d76d45a84831d1307590ee))

- **core:** list every host value with its text or its reason ([92c0e18](https://github.com/katesongsy/dort/commit/92c0e18f7cac0d43c60366fe52e72c422b63cd0f))

- **tui:** drop the host value toggles from the generated draft ([116297e](https://github.com/katesongsy/dort/commit/116297e242a1babc414fd6e4c301731399fc430c))

- **core:** always resolve every host value ([27933e7](https://github.com/katesongsy/dort/commit/27933e7033cb6ad3c2c3ec1746c097bf57b45ec3))

- **tui:** explain template value sources and style the content choice ([b8ad502](https://github.com/katesongsy/dort/commit/b8ad50240c1e7e70b162793bc549e5ce6c8c9774))

- **tui:** highlight Jinja tags in template text views ([4e71bd3](https://github.com/katesongsy/dort/commit/4e71bd3a44568bfd51b753e2fe1f1ff69f085214))

- **templates:** preview the selected source beside the list on wide terminals ([b6c5eaa](https://github.com/katesongsy/dort/commit/b6c5eaa0279e6d33491d8245ef57cd28f51f3c4f))

- **details:** offer template actions in the details and source panes ([4403f43](https://github.com/katesongsy/dort/commit/4403f430289cd7cf5fb7525c96cbb2339f576465))

- **templates:** edit a template file draft in VISUAL or EDITOR with F5 ([77bf98e](https://github.com/katesongsy/dort/commit/77bf98ed11401decd997187cd8689e2da4474f76))

- **ignored:** open path details on Enter and unignore with u ([666327c](https://github.com/katesongsy/dort/commit/666327c2bfdfcc744ded02be7e2c49d553aa74db))

- **tui:** delete a generated file mapping from the Generated page ([db88ac6](https://github.com/katesongsy/dort/commit/db88ac6f1dd366a58c70b7321ab12760115ab352))

- **cli:** review and remove one generated mapping ([5a2b8c0](https://github.com/katesongsy/dort/commit/5a2b8c096a5b6dd111d23eb3315a7f00adc7c3c3))

- **core:** review removing one generated file mapping ([79fd672](https://github.com/katesongsy/dort/commit/79fd672f6a7ee3308bdd6c710c9a01ff8db1566b))

- **tui:** open an explicit Template content list ([1dd2fb1](https://github.com/katesongsy/dort/commit/1dd2fb167d89c488b6991b52a50615d539cf60a3))

- **files:** review and finish a link conversion from the TUI and CLI ([d4e693a](https://github.com/katesongsy/dort/commit/d4e693aa9c90b6111e54ae9c49523a92e7226485))

- **generated:** convert one link mapping into a generated file ([4845fe5](https://github.com/katesongsy/dort/commit/4845fe51187c67bc03c4d54e628359de55826e43))

- **tui:** create a template file and its mapping in one draft ([71569de](https://github.com/katesongsy/dort/commit/71569de515e356dc6cb193072fbff6db95ccf444))

- **core:** create a template file and its mapping in one request ([26ab8d3](https://github.com/katesongsy/dort/commit/26ab8d3a1379ddbb3c9b2028baadc7dd32b2e3e2))

- **files:** create templates/ and delete unreferenced template files ([c04f834](https://github.com/katesongsy/dort/commit/c04f834f6f903a65392d93f1709fc8958e101531))

- **tui:** pick a repository template file in the generated draft ([d9592a1](https://github.com/katesongsy/dort/commit/d9592a1c2b6725648bdc58d36158f50dde9aa53b))

- **tui:** draft a generated file from a repository template file ([e98b9c8](https://github.com/katesongsy/dort/commit/e98b9c8180bf847442fde66290bce6395849d0c0))

- **core:** review template file mappings and recheck the source at approval ([7adb82b](https://github.com/katesongsy/dort/commit/7adb82bd75d6c2a4ea344addd14be223eef6dd36))

- **tui:** browse and edit repository template files ([17fe5b5](https://github.com/katesongsy/dort/commit/17fe5b5c5c4bcac58e52b7cfe14a0123f37c6e25))

- **files:** add reviewed template file commands ([ba2608b](https://github.com/katesongsy/dort/commit/ba2608ba5d3d93da8dca32139f05100969414b8b))

- **services:** format template reviews and outcomes ([d8b34df](https://github.com/katesongsy/dort/commit/d8b34dfe707cb5b5b24349acd887e38e608c3a0f))

- **core:** review and publish template file changes ([907326c](https://github.com/katesongsy/dort/commit/907326cabf4b94a40e4bbb0338e984a8ddd79a64))

- **files:** manage named local template inputs ([9445f71](https://github.com/katesongsy/dort/commit/9445f717d26cd4c0a7fd89604dc5794d2dce3aab))

- **core:** support machine-local template inputs ([18e01bf](https://github.com/katesongsy/dort/commit/18e01bf966615ea7530065dd157135a145684a82))

- **files:** opt in to Jinja and explicit host inputs ([45e07af](https://github.com/katesongsy/dort/commit/45e07afa5487933678bfbe2830c53421fb63f2e5))

- **core:** resolve explicit generated template inputs ([028bcdd](https://github.com/katesongsy/dort/commit/028bcdd2a6508348d7c9b870a0e8e993b3e4f547))

- **core:** add bounded template rendering ([fbdf1c2](https://github.com/katesongsy/dort/commit/fbdf1c2a697c90f24a49559e4eb62a3dafb26b4d))

- **files:** review and resolve tracked generated file drift ([f6a6cba](https://github.com/katesongsy/dort/commit/f6a6cba1b087b45f3b7ff628712124567fb77603))

- **files:** review tracked generated updates and recover explicitly ([1abdc2e](https://github.com/katesongsy/dort/commit/1abdc2eed8f7cdfb511ae90feb0a234f4d0e4749))

- **core:** guard reviewed generated file updates ([54fe378](https://github.com/katesongsy/dort/commit/54fe37800788a3cf904bd73e37f812fe41b345fe))

- **tui:** give generated files a dedicated page ([cede2f2](https://github.com/katesongsy/dort/commit/cede2f237055753aa280d031fedfc78c162e4815))

- **files:** record generated deployments and show drift ([b5e27e0](https://github.com/katesongsy/dort/commit/b5e27e01a5ad21e345b3727d003c40181ac9feb9))

- **files:** review generated deployment in TUI and CLI ([eafdb2e](https://github.com/katesongsy/dort/commit/eafdb2e746ed811ca240c23eac566cb968b2b8db))

- **files:** guard first generated deployment ([5647527](https://github.com/katesongsy/dort/commit/56475277d0964bdcbaa98530eb4132018adca41d))

- **files:** edit generated templates as multiline text ([c62a445](https://github.com/katesongsy/dort/commit/c62a445aa6308c4f8a5aaa6e9b3717327f513a23))

- **files:** author generated recipes in the TUI ([b59f366](https://github.com/katesongsy/dort/commit/b59f366b852bf1b0904e1a97927584b49336a7a7))

- **files:** preview repository-generated configuration ([5830afe](https://github.com/katesongsy/dort/commit/5830afef3c9c682ed4a01e8587a3d49560999ca3))

### Fixes

- use plain ASCII for the Generated page path in messages ([53c6b01](https://github.com/katesongsy/dort/commit/53c6b01bf7e2c92e5ef1a30fdc082c9fc2e0481e))

- **checks:** say where generated files deploy ([742bcc0](https://github.com/katesongsy/dort/commit/742bcc05e90a3d1611328daba3b4727233f9026d))

- **core:** keep generated mappings out of link plan work ([eac9702](https://github.com/katesongsy/dort/commit/eac970205b4461289bcda943425f7e0893618875))

- **core:** stop reporting generated files as unsupported link work ([12b246b](https://github.com/katesongsy/dort/commit/12b246b25941951a16e6f482a4aa8f8fb5c001ec))

- **tui:** name the missing template value and drop the jargon ([d3e8ab4](https://github.com/katesongsy/dort/commit/d3e8ab471ece52e1667f48512f0ee42dde9ab1a0))

- **tui:** compare highlighting styles without raw colors ([0809750](https://github.com/katesongsy/dort/commit/080975020691a49463e2393ab386dae1395957c8))

- **tui:** keep highlighting inside the design roles ([4aa7a4d](https://github.com/katesongsy/dort/commit/4aa7a4dfaa46477a08fb3f9e5e4621c76edd9d81))

- **tui:** end a Jinja tag only outside a quoted string ([86aca62](https://github.com/katesongsy/dort/commit/86aca62a7c91218f258b420cd41d10cf53036a60))

- **tui:** name the template source page ([72f5003](https://github.com/katesongsy/dort/commit/72f5003048cde910366d1781900b30f672042bd8))

- **tui:** sanitize the generated deletion review text ([5704d4b](https://github.com/katesongsy/dort/commit/5704d4b9813609915f8ab1a266caa3a8e2f48bff))

- **tui:** style generated reviews and refresh after conversion ([45cb801](https://github.com/katesongsy/dort/commit/45cb801eb521566b11cb633e7472b59570c0ecdd))

- **tui:** show the discard key in the draft prompt ([4238446](https://github.com/katesongsy/dort/commit/42384467881d32738b72823a89b7d8e195baff6b))

- **tui:** keep the compact Files rail to two rows ([e9ec622](https://github.com/katesongsy/dort/commit/e9ec622ff91bd1a2131f30bec78dee04f57ba25b))

- **tui:** preserve generated drafts until discard ([c24f5a5](https://github.com/katesongsy/dort/commit/c24f5a5272e8907419b49cf32643aeb331a23c3c))

- **tui:** use shared local input list controls ([b4873b8](https://github.com/katesongsy/dort/commit/b4873b807f6879545a01fc845ca0ee3f148a4bdb))

- **app:** initialize template settings on file mappings ([39c0e94](https://github.com/katesongsy/dort/commit/39c0e947644a88ec53a9d095f20dea432dc9cc8e))

- **core:** block unrelated writes during generated recovery ([21890be](https://github.com/katesongsy/dort/commit/21890beff14deb2fc425282c018b2f65eb99f654))

- **core:** bind generated recovery to reviewed pending update ([992eb80](https://github.com/katesongsy/dort/commit/992eb808093695b4537b66cfc56241e73d30f521))

- **tui:** guide generated files to deployment review ([a284a5a](https://github.com/katesongsy/dort/commit/a284a5a67b83e4cf67ee9c1184b878c0f18ecbe1))

- **files:** enforce destination trust before publishing ([c949b92](https://github.com/katesongsy/dort/commit/c949b9263df957bc5f70603a6f27c370d715214a))

- **tui:** redraw after closing the external editor ([b6627b6](https://github.com/katesongsy/dort/commit/b6627b600beda55d6edfee1a21afc57fb6416f2e))

- **files:** keep edit visible in file details ([c08a4a6](https://github.com/katesongsy/dort/commit/c08a4a66737846fc4c3564d1fa12c0ad1896936b))

- **files:** keep line endings from the external editor ([d93486b](https://github.com/katesongsy/dort/commit/d93486bf83a231f3f53823fdbd39f3228cc7cf02))

- **files:** preserve actions in narrower terminals ([20a4849](https://github.com/katesongsy/dort/commit/20a4849a2f42c8bc62beef0d0e556e19b0b975cd))

- **files:** append generated inputs to the right mapping ([4857b5b](https://github.com/katesongsy/dort/commit/4857b5b372cef117fe5a2fcaf611f2ae7236eccf))

### Maintenance

- Merge pull request #37 from katesongsy/release/0.4.0 ([3953c13](https://github.com/katesongsy/dort/commit/3953c13d08e600a3cb056cf12e01a6bf8c95e133))

- Merge pull request #36 from katesongsy/fix/ascii-generated-path ([c261665](https://github.com/katesongsy/dort/commit/c261665114842646734e0ada9c5be35583e4bfbd))

- Merge pull request #35 from katesongsy/feat/host-values-view ([0feaf01](https://github.com/katesongsy/dort/commit/0feaf01b10af4dc08bf031cfbca1fecdcd387953))

- Merge pull request #34 from katesongsy/fix/check-generated-note ([41ffc2a](https://github.com/katesongsy/dort/commit/41ffc2ab86b48b0702bc25cf51c6479d21d39c2c))

- Merge pull request #33 from katesongsy/feat/host-values-always ([dc07f81](https://github.com/katesongsy/dort/commit/dc07f819c14cc7950a26e85fc382f2769a5bb1e2))

- Merge pull request #32 from katesongsy/fix/plan-generated-note ([ae5098d](https://github.com/katesongsy/dort/commit/ae5098dc010aedeb6bf15a351c1dc398434d67d7))

- Merge pull request #31 from katesongsy/fix/missing-input-message ([63595c0](https://github.com/katesongsy/dort/commit/63595c0989288fe2f19247af6249271088ac6849))

- Merge pull request #30 from katesongsy/feat/jinja-highlight ([723401c](https://github.com/katesongsy/dort/commit/723401ceda222c40b05461af468e3f324181f890))

- Merge pull request #29 from katesongsy/feat/page-polish ([f88fd18](https://github.com/katesongsy/dort/commit/f88fd188d804222ea7bc974dd60d9a24bcb27004))

- Merge pull request #28 from katesongsy/feat/delete-mapping ([b2e2e37](https://github.com/katesongsy/dort/commit/b2e2e372e85afa23a392ff83f3d9724a46917638))

- Merge pull request #27 from katesongsy/feat/content-choices ([11083fa](https://github.com/katesongsy/dort/commit/11083fac38266d023b9c95ba83d33f4f4a3eecd3))

- Merge pull request #26 from katesongsy/feat/convert-link ([48a326a](https://github.com/katesongsy/dort/commit/48a326aeec0815d4bdff4d7700309b6b016f98b3))

- Merge pull request #25 from katesongsy/feat/template-folder-delete ([d87bd05](https://github.com/katesongsy/dort/commit/d87bd05052d934715ca9d712cbe60c50708f72d2))

- Merge pull request #24 from katesongsy/feat/compose-generated ([b8a7bf3](https://github.com/katesongsy/dort/commit/b8a7bf381d18811303311cb3d5e861cbb17dacfd))

- **core:** make Jinja the only template language ([8f5d688](https://github.com/katesongsy/dort/commit/8f5d6881d2ac1854b492783b849680d82d654956))

- Merge pull request #15 from katesongsy/feat/generated-configuration-update ([da5ec5a](https://github.com/katesongsy/dort/commit/da5ec5ab4bb142c0efeafbc78f77ffc0333adf79))

- Merge pull request #14 from katesongsy/feat/generated-configuration-page ([88456e3](https://github.com/katesongsy/dort/commit/88456e3c4f0b548378e6caa9e422e5f1766bb221))

- Merge pull request #13 from katesongsy/feat/generated-configuration-drift ([767e38e](https://github.com/katesongsy/dort/commit/767e38ed1ad5d4543fde3f79c521a1adc76c6133))

- Merge pull request #12 from katesongsy/feat/generated-configuration-deploy ([b2ddaa2](https://github.com/katesongsy/dort/commit/b2ddaa21341857b0b7aab0d7e9782fe4c7bc3643))

- Merge pull request #11 from katesongsy/feat/generated-configuration-setup ([4d50886](https://github.com/katesongsy/dort/commit/4d508866f0fe1886304f6ac5da7e393e92e544a8))

- Merge pull request #10 from katesongsy/feat/generated-configuration-preview ([3894655](https://github.com/katesongsy/dort/commit/38946551c33ebd66b14d6b322badd8eded9b9ef8))

### Refactoring

- **core:** name the unreadable host value list for what it holds ([01a233d](https://github.com/katesongsy/dort/commit/01a233d37f87329bd0928169e098c7d9d5fa4ba0))

- **core:** name the folder durability flag for what it means ([1795527](https://github.com/katesongsy/dort/commit/1795527cb9ce20415feb523cce3bdaca837a117e))

### Tests

- **core:** match the clarified missing-value wording ([7147928](https://github.com/katesongsy/dort/commit/7147928b4db8244f85b70200abb53965f79d489f))

- **tui:** unignore with u in the terminal gate ([00df553](https://github.com/katesongsy/dort/commit/00df5533bb8ad0c913afffefd965d3ff82ce610f))

- **details:** use contains for the list action check ([dfc0ba2](https://github.com/katesongsy/dort/commit/dfc0ba2de2c1a302f19d989baecbb66fa1b4172d))

- **files:** document the live link conversion proof ([d3aa5e7](https://github.com/katesongsy/dort/commit/d3aa5e715cd48653729ede453dd9ba7085ca353d))

- **files:** prove link conversion, cancel, refusal, recovery and narrow layout ([c6c5cf1](https://github.com/katesongsy/dort/commit/c6c5cf1272188c6e8c2ae484c305069e41414990))

- **generated:** prove a conversion keeps every other mapping ([ed9bfb8](https://github.com/katesongsy/dort/commit/ed9bfb8ce35061d8ea8499210b20665137410da7))

- **generated:** keep the temp folder alive and stabilise the reviewed source ([b7f15c2](https://github.com/katesongsy/dort/commit/b7f15c22e86b0a8ea56e106ee2f53cb2af85063a))

- **files:** document the combined template creation proof ([f31443c](https://github.com/katesongsy/dort/commit/f31443c6d424a69fd83110a140fa964a87960b8f))

- **tui:** cover the new template file draft ([67f648c](https://github.com/katesongsy/dort/commit/67f648cdd409244d29effeffdc3da0d5cc5f5b3a))

- **files:** document live template source picker proof ([05be026](https://github.com/katesongsy/dort/commit/05be026d29ce1ae2166670cc932fca33b2a29a3b))

- **files:** document live repository template proofs ([d982f34](https://github.com/katesongsy/dort/commit/d982f343c5715d5e2a6777b2a416d60331c06a69))

- **tui:** show the edit action in the proof viewport ([1c147e7](https://github.com/katesongsy/dort/commit/1c147e7f6815f5cf60f74ddf17fbb2c97f01e11e))

- **files:** document live machine-local inputs proof ([ed73a56](https://github.com/katesongsy/dort/commit/ed73a56b6d033b89a4e1100aa1f9ea6df1753e52))

- **files:** document live Jinja and host input proof ([d9cde50](https://github.com/katesongsy/dort/commit/d9cde50e11b5bc078f6027778c6df1dea9414775))

- **files:** document local replacement and recreation proofs ([431ce60](https://github.com/katesongsy/dort/commit/431ce60ca4d163bb2352c8c366053348a44ddb30))

- **files:** document live generated update proof ([5cb2b3d](https://github.com/katesongsy/dort/commit/5cb2b3d92564664c09f25523da948a82e85ffa4e))

- **tui:** drive the Generated page in live proofs ([19072d8](https://github.com/katesongsy/dort/commit/19072d8776705a64037f1c60481ea21c2289f164))

- **files:** document live generated drift proof ([52cb85d](https://github.com/katesongsy/dort/commit/52cb85dd4e7b4edb9f2a7f4a477bd82202e91011))

- **files:** document live generated setup proof ([5ae5d11](https://github.com/katesongsy/dort/commit/5ae5d11acf88fdfa2c3f9a2818bf553491ad0dab))

- **files:** document live generated preview proof ([fca570e](https://github.com/katesongsy/dort/commit/fca570e958628828f8f0d79618334cf37815a097))
## v0.3.0 — 2026-11-26

### Documentation

- **verify:** cover form reference pickers ([e688e39](https://github.com/katesongsy/dort/commit/e688e39810f1f87fe5c4f1137cb67ebac6234444))

- **verify:** map the PF1 help journey ([37223c8](https://github.com/katesongsy/dort/commit/37223c877497aefb0525cf634013d444f2ed894e))

- **manifest:** state repair scope without negation ([246e4c2](https://github.com/katesongsy/dort/commit/246e4c256aa86fc8804111596ec66eb04f08c024))

### Features

- **tui:** pick declared profiles and tools in forms ([8fff2ff](https://github.com/katesongsy/dort/commit/8fff2ff5a95c8a51c17adb83e1ddddd25b678f80))

- **tui:** teach Dort workflows in PF1 help ([f7ce623](https://github.com/katesongsy/dort/commit/f7ce6233f47ccb232e434b80dfa5cd51d6c5283b))

- **tui:** clarify scope and validation feedback ([40813b3](https://github.com/katesongsy/dort/commit/40813b3660271003d80bb5b57b1fe6c6c52b5fcf))

- **tui:** put environment actions where users need them ([5994491](https://github.com/katesongsy/dort/commit/5994491094140f4e5b86404c3db5000441b2b56b))

- **tui:** choose profile defaults with toggle rows ([b679d09](https://github.com/katesongsy/dort/commit/b679d090b04d3051dd66f3b4e4bda9f7fd7e07b7))

- **tui:** split profile actions into named forms with field help ([d9420ca](https://github.com/katesongsy/dort/commit/d9420cab5a6c9be43cddd37fd4832379633edea9))

- **tui:** repair unregistered manifests with a reviewed diff ([1501348](https://github.com/katesongsy/dort/commit/1501348daaf0e27e52cf71b81af65351145f7f77))

- **tui:** check standalone tools and remember tool settings ([9508abb](https://github.com/katesongsy/dort/commit/9508abb4194b342d55fd6b4aa5c9c7404626801c))

- **tui:** manage registered repositories ([294cfed](https://github.com/katesongsy/dort/commit/294cfedf83fc2eaeafdfe1cfa6b9327607ad1782))

- **tui:** define profiles and edit file mappings ([5748766](https://github.com/katesongsy/dort/commit/574876608eab8ea235e8235c964507f9625e4ae3))

- **environment:** add saved profiles, clone, and resumable plans ([eff286a](https://github.com/katesongsy/dort/commit/eff286a3aa04420ae092529478eb537941c1d7b7))

### Fixes

- **environment:** review and preserve abandoned runs ([77bc998](https://github.com/katesongsy/dort/commit/77bc99861527f8af4c537b649d158c439c0f4c25))

- **tui:** let temporary profiles resolve inactive dependencies ([412a2fd](https://github.com/katesongsy/dort/commit/412a2fd352c685de73c5bde67912cb3a3be254f1))

### Maintenance

- Merge pull request #9 from katesongsy/feat/form-reference-pickers ([3e866f9](https://github.com/katesongsy/dort/commit/3e866f969d9126560481459c8f1fc08bfa12f86a))

- Merge pull request #8 from katesongsy/feat/pf1-help ([4ede805](https://github.com/katesongsy/dort/commit/4ede80526892bc94267b79fa2623f3e4a1b4dcd6))

### Tests

- **tui:** leave file operation results through Done ([13a91f6](https://github.com/katesongsy/dort/commit/13a91f63a8c0a80104b6a89d34b39f3c6de3cb65))

- **tui:** select the adoption preview action directly ([1f8c3c4](https://github.com/katesongsy/dort/commit/1f8c3c4427bd89b89fc2560802fcce8851bc4309))

- **tui:** follow visible tool review and help text ([8895d80](https://github.com/katesongsy/dort/commit/8895d800ee3a78d88ec2739313886a555636f639))

- **tui:** wait for the profile form after closing PF1 help ([0a1dd9b](https://github.com/katesongsy/dort/commit/0a1dd9ba85adf0df4cfe88678ae1a242f56368f2))
## v0.2.0 — 2026-11-24

### Documentation

- verify downloads with release checksums ([64812a7](https://github.com/katesongsy/dort/commit/64812a71985ba399f8b4fb66b958a103eb5a1b1a))

- **manifest:** explain v0.1 manifest upgrades and file previews ([98a670f](https://github.com/katesongsy/dort/commit/98a670f4faf8af443350144d84d90fba161cc9c6))

- **verify:** describe focused panes and deliberate approval ([921681c](https://github.com/katesongsy/dort/commit/921681c4d79046ba811d40d804d245ee993b4659))

- **design:** show the actual terminal reference offline ([c4c8825](https://github.com/katesongsy/dort/commit/c4c882560dc54e3bc6259abbf98c193389b9e9a1))

- **design:** add offline Dort TUI reference site ([4c37d3c](https://github.com/katesongsy/dort/commit/4c37d3cd1a9352e21aef872e38ad3b2d21ebb884))

- **install:** document the script and gate it in CI ([e30b5a9](https://github.com/katesongsy/dort/commit/e30b5a9a6fe3ed3bcaae4684bcd061ea5874ac12))

- clarify test runner and pin planner invariants model check ([c5c15fe](https://github.com/katesongsy/dort/commit/c5c15feb3b209935d18321c307ec814691834796))

- simplify guides and consolidate contributor documentation ([2fa5af2](https://github.com/katesongsy/dort/commit/2fa5af206bda4fc27ad3cf9d8017b3920fbe744b))

- streamline agent instructions ([68e3060](https://github.com/katesongsy/dort/commit/68e30605c64540ea9ffc48c1e404288eba2c6235))

- add Homebrew and mise installation channels ([94d6fcd](https://github.com/katesongsy/dort/commit/94d6fcd34fd17f692040ccfaa899c0eab66c55e1))

- document crates.io installation and publication ([81550f7](https://github.com/katesongsy/dort/commit/81550f7355ad4347a8f9ee361bc6d87110a914af))

### Features

- **tui:** preview managed content automatically and quiet directory rows ([ee5327b](https://github.com/katesongsy/dort/commit/ee5327ba69bbe67b1a786e8532a72c8068b779cf))

- **tui:** preview content, follow links and fold with arrows ([ec5b1cc](https://github.com/katesongsy/dort/commit/ec5b1cc6dad7735f1176faafdefc0066bca560f8))

- **tui:** focus ignored paths and session pickers ([da6c40f](https://github.com/katesongsy/dort/commit/da6c40fd4da5c19a44ecd928c7e87b4b8dd0330b))

- **tui:** focus declared, installed, and attempt workspaces ([4411045](https://github.com/katesongsy/dort/commit/4411045cece41ad5390295b3e21c28a3200214ea))

- **tui:** migrate Files and Git to shared workspace focus ([883557b](https://github.com/katesongsy/dort/commit/883557b3a88b7aa991f43e276422dabd4f49d040))

- **tui:** share split workspace focus and migrate Recovery ([1882ed7](https://github.com/katesongsy/dort/commit/1882ed715feaca55993c8c5f575203943e4319ec))

- **design-system:** export reference terminal captures ([2c5fc42](https://github.com/katesongsy/dort/commit/2c5fc42d6179792384578aaf9b84486d21ccb1fd))

- **design-system:** add standalone recovery reference terminal ([bc71fb2](https://github.com/katesongsy/dort/commit/bc71fb28926ac8f5124a17987a299b218b8db773))

- **tui:** preview the selected Git file patch ([22acfa1](https://github.com/katesongsy/dort/commit/22acfa1ae34884c7501d6200bbd8f9725871c522))

- **git:** read a patch for literal selected paths ([83a37ee](https://github.com/katesongsy/dort/commit/83a37ee76193a5ce02f5c18796b14759896e9abc))

- **tui:** give shared workbench chrome the Signal style ([0dec0a5](https://github.com/katesongsy/dort/commit/0dec0a535bd7dfb4933a1bd6038d8a87548c57a8))

- **tui:** give dialogs and split panes more room ([9cf6671](https://github.com/katesongsy/dort/commit/9cf6671bb7280b2c32ac320cc67af51bc936969e))

- **tui:** simplify file review actions ([671ea66](https://github.com/katesongsy/dort/commit/671ea66f3b3cac1b2b65ba27c952e9b36bd858b0))

- **install:** install dort from the release archive after a checksum check ([939956a](https://github.com/katesongsy/dort/commit/939956a812d842862cd7337c186f4499d1779b3f))

- **tools:** support Homebrew and npm on macOS, Linux and WSL ([189ee1e](https://github.com/katesongsy/dort/commit/189ee1e8b0043ca845394081c3fe1dbee621627e))

- **tui:** improve navigation and menu interactions ([4d6a4b0](https://github.com/katesongsy/dort/commit/4d6a4b073cf7b155a49ce266927f1f9c27fa94d7))

- **tui:** refine navigation and seed tool declarations from inventory ([7f01069](https://github.com/katesongsy/dort/commit/7f010691a5286605e686c7e1f566e8a37638e902))

- **tui:** migrate workbench to calm navigation ([578a7ca](https://github.com/katesongsy/dort/commit/578a7ca95a781c893d040fce081fc6191b04f501))

- **tui:** enforce shared design system and calm inventory ([bbc5109](https://github.com/katesongsy/dort/commit/bbc5109721752e8fda74daea0ae3c4162dfc7655))

- **tui:** unify workbench interactions and fresh-review outcomes ([2f8fac1](https://github.com/katesongsy/dort/commit/2f8fac1a306649c00098c0f7a2dff9057a2f662f))

- **tools:** install missing Ubuntu packages noninteractively ([c8f4999](https://github.com/katesongsy/dort/commit/c8f49999cdbb801c465ef2a7b1f75b69257160ca))

- **tools:** install missing Homebrew core formulae ([1ccf308](https://github.com/katesongsy/dort/commit/1ccf308260ac0acc82ea5392ab9d9edcf2d134b7))

- **tools:** install exact npm packages with guarded runtime scopes ([6fe32ab](https://github.com/katesongsy/dort/commit/6fe32ab9c10e235d55b8667e2a367bbc66968433))

- **tools:** install exact mise versions with guarded attempt closure ([a93e65c](https://github.com/katesongsy/dort/commit/a93e65c71865046f29e7119de6e1024d5dc38b60))

- **tools:** discover inspection defaults with one confirmation ([44ba6bc](https://github.com/katesongsy/dort/commit/44ba6bcc47eccc6984112d7fdb4220743624b8bb))

- **tools:** add manifest-only declarations and simple confirmations ([7c07143](https://github.com/katesongsy/dort/commit/7c07143f79cc06cb8c9bf66e4916c047097b72c4))

- **tools:** describe non-executable install commands and risks ([d61431a](https://github.com/katesongsy/dort/commit/d61431afb1dcf6a90383fcd1544528310d10bcfd))

- **tools:** reconcile explicit session snapshots with binary metadata ([6e17376](https://github.com/katesongsy/dort/commit/6e1737636397b56e4b23bf6e81507439061c0019))

- **tools:** classify package claims with pure dependency planning ([7c24826](https://github.com/katesongsy/dort/commit/7c24826adf67f865925758eb837e7385cea311a1))

- **tools:** expose approved inspection in CLI and TUI ([1253175](https://github.com/katesongsy/dort/commit/1253175935827cab63ada221baefb9e241b83df4))

- **tools:** add explicitly approved provider inspection core ([593f64e](https://github.com/katesongsy/dort/commit/593f64e05606a0a03f035f6f2cd600ff8cfd3c1f))

- prepare crates.io source packages ([3a941af](https://github.com/katesongsy/dort/commit/3a941af1ec58c5d46bfcf4372563ff7cf9297d8d))

### Fixes

- **tui:** keep reader facts and limits after the reorder ([c4a558f](https://github.com/katesongsy/dort/commit/c4a558f7acb2e6c99ec7dda65d9d37e652f74afa))

- **tui:** put reader tasks before provenance ([d1f1896](https://github.com/katesongsy/dort/commit/d1f18960b82868b08db81e1164da009bc2ebd987))

- **tui:** reject review evidence from a different viewport ([6786c74](https://github.com/katesongsy/dort/commit/6786c74f39de89d312c39f4332c0d49c4484c96f))

- **tui:** gate approval on the rendered effects tail ([2c31deb](https://github.com/katesongsy/dort/commit/2c31deb06cf5c6f0090e530420af2a9871e74327))

- **tui:** keep local navigation out of batch drafts ([a1e131f](https://github.com/katesongsy/dort/commit/a1e131ffb623dfbff38f7fc2208ba2d1c78d0c99))

- **tui:** keep workspace chrome and pointer focus consistent ([1e4a50d](https://github.com/katesongsy/dort/commit/1e4a50de8262eb8f9bbc0decc7fe4d2295b99551))

- **tui:** require the full report tail before approval ([32b08a4](https://github.com/katesongsy/dort/commit/32b08a48246275dc17f1be8b9a6d24ac88fa2b83))

- **tui:** require deliberate approval for guarded reviews ([374879d](https://github.com/katesongsy/dort/commit/374879d385a0f91b301d254b4636664f36a1c2a9))

- **tui:** keep reader wrapping and row targets aligned ([760d609](https://github.com/katesongsy/dort/commit/760d60975269766c5de5c387de313a3288e44107))

- **tui:** make operation reports easier to scan ([d2e60be](https://github.com/katesongsy/dort/commit/d2e60be0a46a8cbeb64baf3a248fa2cb21a71537))

- **tui:** make package manager choices discoverable ([cfd0a78](https://github.com/katesongsy/dort/commit/cfd0a78edd417ee629fa9f9c423356ca9d9151ea))

- **tui:** distinguish Help headings from body text ([1ff3fb8](https://github.com/katesongsy/dort/commit/1ff3fb87b926d166b4f5abb22bff46eee8db7082))

- **ci:** wait for the selected file in the unmanage test ([420f44d](https://github.com/katesongsy/dort/commit/420f44dee0674cc9f0e7fdaca2174dfa4787cddf))

- **tui:** return tool declarations to Installed ([2010030](https://github.com/katesongsy/dort/commit/20100304b93de45fb6a264238c6ebe3401b5c8cf))

- **ci:** include gzip in the installer fixture PATH ([84c55d8](https://github.com/katesongsy/dort/commit/84c55d889131f714a12a08413e978ead846c3f22))

- **tui:** keep review selection and details in view ([ab61fa9](https://github.com/katesongsy/dort/commit/ab61fa9d04bd3e72151c421aaa7db0b8bb5b90f8))

- **test:** resend a key the app refused during owned work ([0422755](https://github.com/katesongsy/dort/commit/04227552668e21b8611fbc601dbcb530409d7cba))

- **tools:** raise the install metadata bound and name its size ([8ab5c9f](https://github.com/katesongsy/dort/commit/8ab5c9f366e0c20b14ef565d287baa4b272804ff))

- **test:** order a lone Esc before the next PTY key ([332dc17](https://github.com/katesongsy/dort/commit/332dc173c93d415dcdd0aba8e26304fd9abb1245))

- **core:** return errors from the write paths instead of panicking ([54aa737](https://github.com/katesongsy/dort/commit/54aa73783ed0579b3a4db0ed32b3fb54b644a749))

### Maintenance

- Merge pull request #7 from katesongsy/refactor/tui-design-adoption ([00bbeb0](https://github.com/katesongsy/dort/commit/00bbeb0b41ab9b61d8b7effdfcb59f3d3bdfb728))

- Merge pull request #6 from katesongsy/feat/tui-design-standard ([9f6d21d](https://github.com/katesongsy/dort/commit/9f6d21d6ebe7a567c309521f960f17b25edb088d))

- **design:** verify the reference and offline captures ([73f5086](https://github.com/katesongsy/dort/commit/73f508661dc590d6f980f0bdfb19d0b785087474))

- Merge pull request #5 from katesongsy/fix/tui-report-hierarchy ([1818bc2](https://github.com/katesongsy/dort/commit/1818bc2375fd30ad84da9d020ca4e6fda3690785))

- add .audit/ to gitignore ([1bb5d3f](https://github.com/katesongsy/dort/commit/1bb5d3fc1bda5d3b7fb12f5b02a6bb8864f28f7c))

- Merge pull request #4 from katesongsy/feat/tui-choice-git-preview ([303c7ce](https://github.com/katesongsy/dort/commit/303c7ceeec57b198705d5d5a6ea3b0dec4963ec5))

- Merge pull request #3 from katesongsy/feat/tui-signal ([6972e3d](https://github.com/katesongsy/dort/commit/6972e3d20efcd8d4d0134ec169f4de2470077db5))

- Merge pull request #2 from katesongsy/feat/review-navigation ([ff6f1d4](https://github.com/katesongsy/dort/commit/ff6f1d464fa140d1297c5735c8b3c6f91f83b79c))

- Merge pull request #1 from katesongsy/refactor/agents-rules-findings ([19acb99](https://github.com/katesongsy/dort/commit/19acb99fd82bda73dc7962970163b00c5e1a8068))

- run the documented test runner instead of serial cargo test ([c0f27da](https://github.com/katesongsy/dort/commit/c0f27daf2db20014ea26b769626b5e598d986601))

- run branch work once, on the pull request ([b957e1c](https://github.com/katesongsy/dort/commit/b957e1cf5d439b508b7888445bb1463434031c01))

- **docs:** gate the writing rules and rename the changelog ([597c0c9](https://github.com/katesongsy/dort/commit/597c0c939e312d0a3a5fa669cfba4b831fa92841))

- **pi:** track verify-dort project skill ([4cb6bea](https://github.com/katesongsy/dort/commit/4cb6beab155284b6c0d572a91a2c16adcaa49941))

- ignore local pi agent directory ([2ddd369](https://github.com/katesongsy/dort/commit/2ddd36921abaded50fded1fb1c6be2a258683937))

- Add code principles to AGENTS.md ([60a13b0](https://github.com/katesongsy/dort/commit/60a13b0ad44a5818d45e7d402508f36979b784a7))

- Drop Ctrl-K Actions overlay and Ctrl-G menu ([e31fa09](https://github.com/katesongsy/dort/commit/e31fa0985a869d299928bc423343c57b76a67682))

- validate mise independently from Homebrew ([bbf8e0d](https://github.com/katesongsy/dort/commit/bbf8e0d6e21a6ca9e45740ec911e91bcb33f3117))

### Refactoring

- **tui:** open reviews on their full effects ([7bda638](https://github.com/katesongsy/dort/commit/7bda6381ea6c00e462a7ac2433a2363fbc8dc151))

- **tui:** remove unreachable confirmation dialog ([720d3bd](https://github.com/katesongsy/dort/commit/720d3bdf5c5933d24313c708a372143de96c8130))

- **tui:** share report text roles and pane focus ([51971c7](https://github.com/katesongsy/dort/commit/51971c756f0e64ac090a6242e020a78627258045))

- **tui:** share report readers and approval controls ([8abbe07](https://github.com/katesongsy/dort/commit/8abbe0746be0cebfc798b24d9f9b91a2d773847e))

- **tui:** share selectable collections and row targets ([51a3687](https://github.com/katesongsy/dort/commit/51a3687dbeb2023c83546cf63b4c384b3ca19dad))

- **tui:** give each feature its own result handling ([bfba7ac](https://github.com/katesongsy/dort/commit/bfba7ace78207cfe4a9bda79b28678b733e2832b))

- align UI copy and source notes with contributor rules ([df0fcdb](https://github.com/katesongsy/dort/commit/df0fcdbb9aa115d74a6ca4b48286e57e6a45ebf9))

### Tests

- **core:** previews show local sensitive-looking text ([f07d59e](https://github.com/katesongsy/dort/commit/f07d59e9a7c7161090f75acdc0e5cb91c7a2c39c))

- **tui:** drive the rendered tail before approval ([14b7c05](https://github.com/katesongsy/dort/commit/14b7c05b5d151c873a2ac6e214f4b74ec292ebde))

- **tui:** guard the single deliberate approval key ([c1f0e2c](https://github.com/katesongsy/dort/commit/c1f0e2c83cc02d9764500e1ee274d1d1a950c834))

- **tui:** prove the last effect is visible before approval ([7a8be0b](https://github.com/katesongsy/dort/commit/7a8be0bf5d36d01343bca9710d3d3301eec3268b))

- **tui:** check confirmation styling with the deliberate key ([564ae0e](https://github.com/katesongsy/dort/commit/564ae0e6ea260a2697699d571565ea21cf925367))

- **tui:** exercise deliberate approval journeys ([2e067ae](https://github.com/katesongsy/dort/commit/2e067ae051071bde5e06bda5c5a28a40e55f60dc))

- **tui:** guard shared collection and review boundaries ([ed8f940](https://github.com/katesongsy/dort/commit/ed8f940d6f9d688809d625cdfe7849fd6cd299be))

- **tui:** verify dropdowns and automatic Git previews ([160f5aa](https://github.com/katesongsy/dort/commit/160f5aa620d3aef67f762247fcc2093c3db3111d))

- **tui:** drive the new file review keys ([749c976](https://github.com/katesongsy/dort/commit/749c9769fb065c1d9e1fd020ef24e3e04b8780ff))

- **install:** drive install.sh against a loopback release fixture ([26a4edf](https://github.com/katesongsy/dort/commit/26a4edfbdd3b94d6409f3b351aa144d7659e4e47))

- **verify:** prove the disposable HOME path in CI ([0e43585](https://github.com/katesongsy/dort/commit/0e43585f91f1f278a30952ffbed7cddd1f72c7f9))

- serialize independent workspace test cases ([cfe38c7](https://github.com/katesongsy/dort/commit/cfe38c70d18bffea02f43130382ebd97db98c535))

- isolate bootstrap subprocess fixtures ([2f93d88](https://github.com/katesongsy/dort/commit/2f93d88b815c77d05417b525eae663fde244ae02))
## v0.1.0 — 2026-11-08

### Documentation

- align architecture with bounded storage coverage ([a0bf1cf](https://github.com/katesongsy/dort/commit/a0bf1cf56161d824be74f3b24232ad366b4e2f26))

- migrate end-user guides to docs/user and add validation gates ([cfaea64](https://github.com/katesongsy/dort/commit/cfaea6432c9875f129caba4e7f4f548d0e6d6fd6))

- Add initial README ([1f32976](https://github.com/katesongsy/dort/commit/1f3297636c7d64be7d7d13fb979e6ca6caab5348))

### Features

- **release:** prepare v0.1.0 native binary distribution ([8496939](https://github.com/katesongsy/dort/commit/84969390c323379fb06555fdc15655bf6f472b36))

- **tui:** separate menu navigation from contextual actions ([0d9e482](https://github.com/katesongsy/dort/commit/0d9e48225904690caeac61b3e45fd786fd1086bc))

- **tui:** add contextual actions and help with visible ignore controls ([0d98d8d](https://github.com/katesongsy/dort/commit/0d98d8dea4398ab1fb5699605f16d43f23893aea))

- **discover:** add persistent ignores and focused batch editing ([ec04936](https://github.com/katesongsy/dort/commit/ec0493618720ba92cc5e0746d7ad2873fca71e17))

- **tui:** support ASCII and monochrome terminals ([0e823be](https://github.com/katesongsy/dort/commit/0e823be7e385a8710b032ac50116ce64e283baaf))

- **tui:** add structured task activity and outcome panels ([c45f144](https://github.com/katesongsy/dort/commit/c45f144aae7e8c3d7664ea129f34b88c20a2a72b))

- **files:** add tree selection and guarded batch transactions ([186e2be](https://github.com/katesongsy/dort/commit/186e2be1e77f666a4ad1c8c17060d45b3ab73daf))

- **tui:** add direct keyboard and mouse navigation ([2ef224e](https://github.com/katesongsy/dort/commit/2ef224e738625cfd8c7bb879bc3b705bf520d3e5))

- **tui:** add contextual search-first action palette ([b6de53f](https://github.com/katesongsy/dort/commit/b6de53fde6bff4fe991bebaab26ac55a15cd6a7f))

- **tui:** add typed session pickers and reachable compact details ([bd80394](https://github.com/katesongsy/dort/commit/bd80394eaa822c1d095259bd58bca9900f8e9164))

- **tui:** add typed Git metadata tables and details ([2246363](https://github.com/katesongsy/dort/commit/2246363aacae5b85b3a2460e56c757726aee7592))

- **tui:** render typed recovery transactions and contextual actions ([b73f503](https://github.com/katesongsy/dort/commit/b73f50305f690d52b43736a47d905675272a04a7))

- **tui:** add typed overview and checks dashboards ([1334159](https://github.com/katesongsy/dort/commit/133415987b64672d13235f92480bcf7267fbcb07))

- **tui:** introduce styled workbench and structured file workflows ([b3d514b](https://github.com/katesongsy/dort/commit/b3d514be2c297ea2624651cf93a5b9c349a95ec4))

- **tui:** complete recovery and diagnostic workflows ([6b1aa91](https://github.com/katesongsy/dort/commit/6b1aa9196a86856c535699030560fe515024567f))

- **tui:** add read-only Git workflows and gated patch viewing ([ada7aa7](https://github.com/katesongsy/dort/commit/ada7aa7341d0847615b210c09447d5009b89163e))

- **tui:** complete local file workflows and manifest checks ([809ab5c](https://github.com/katesongsy/dort/commit/809ab5c17e1401fffa2d0fae164f410c9df14230))

- **tui:** add discoverable actions and guided repository onboarding ([30f8633](https://github.com/katesongsy/dort/commit/30f863358f9c228866533301172693f32db57ce2))

- **tui:** add guarded file and recovery workflows with responsive progress ([352b0a1](https://github.com/katesongsy/dort/commit/352b0a1cfbdf82af677afd725709b7ed0155900f))

- **cli:** add approved file lifecycle and recoverable repository bootstrap ([20ac569](https://github.com/katesongsy/dort/commit/20ac56918e73fb9e1efecf0ba5ff292dd336934d))

- **git:** add hardened read-only status and diff inspection ([bb1b897](https://github.com/katesongsy/dort/commit/bb1b897d5e2fbab5c9aaab56a952fe117f328d4a))

- **core:** add recoverable link apply and unmanage lifecycle ([5a2c015](https://github.com/katesongsy/dort/commit/5a2c015254935203e5e1520c4714e9d3615e81bf))

- **core:** add recoverable adoption and maintained project documentation ([e4df958](https://github.com/katesongsy/dort/commit/e4df958c71f0a6e45779bea398a4909ee0092c5c))

- Add secure read-only file observation and pure lifecycle plans ([a8052f4](https://github.com/katesongsy/dort/commit/a8052f413218e1eec9ad3e4cc909a7099a59e71b))

- Implement read-only foundation and isolated local state APIs ([a85f3ed](https://github.com/katesongsy/dort/commit/a85f3edf932a281eeefae1341313b2f0bb872b29))

### Fixes

- **release:** bundle dependency and Rust library notices ([09d3d4f](https://github.com/katesongsy/dort/commit/09d3d4fc5b1bac6d521c2adf01d7f26cadcfe5b1))

- **tui:** polish navigation, reviews and managed-file workflows ([065d364](https://github.com/katesongsy/dort/commit/065d3647b2cd62f3bdb9eaae9a6ca1725e94ff6c))

- **tui:** improve compact navigation and discovery eligibility ([57dc8d3](https://github.com/katesongsy/dort/commit/57dc8d3ea7429fee3ba5d54676a0b2aad0fab50c))

### Maintenance

- init ([bc0198e](https://github.com/katesongsy/dort/commit/bc0198eae64ec98af0aa2bcd8a7bb6a8da1ee5c8))

### Tests

- cover batch and inverse ENOSPC failures ([8a715d8](https://github.com/katesongsy/dort/commit/8a715d8647fd7679e04de1775dedbddb182dde3b))

- validate bounded macOS cross-device refusals ([5db5157](https://github.com/katesongsy/dort/commit/5db5157ecaeb7b9fc55be8458de19112171849bc))
