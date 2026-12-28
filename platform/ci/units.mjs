export const config = {
  version: 1,

  invalidations: [
    {
      paths: [
        "MODULE.bazel",
        "MODULE.bazel.lock",
        ".bazelrc",
        ".bazelversion",
        ".bazelignore",
        "BUILD.bazel",
        "platform/bazel/**",
        "mise.toml",
        "mise.lock",
        "platform/workstation/bin/**",
        "fnox.toml",
      ],
      platforms: ["*"],
    },
    {
      paths: ["MODULE.bazel#maven"],
      platforms: ["android"],
    },
    {
      paths: ["MODULE.bazel#native"],
      platforms: ["native", "bazel"],
    },
    {
      paths: ["platform/bazel#native"],
      platforms: ["native"],
    },
    {
      paths: ["platform/android/**"],
      platforms: ["android"],
    },
    {
      paths: ["rust-toolchain.toml"],
      platforms: ["native", "bazel"],
    },
    {
      paths: ["requirements-test.txt"],
      platforms: ["python", "quality"],
    },
    {
      paths: [".github/workflows/ci.yml"],
      platforms: ["*"],
      deploy: false,
    },
    {
      paths: [".github/workflows/_unit.yml"],
      platforms: ["python"],
      deploy: false,
    },
    {
      paths: ["platform/mise-tasks/ci/union.sh", "platform/ci/bazel_report.mjs"],
      platforms: ["bazel"],
      deploy: false,
    },
    {
      paths: [".github/workflows/_deploy-control.yml"],
      platforms: ["*"],
      deploy: false,
    },
    {
      paths: [".github/workflows/_android.yml"],
      platforms: ["android"],
      deploy: false,
    },
    {
      paths: [".github/workflows/_python.yml"],
      platforms: ["python"],
      deploy: false,
    },
    {
      paths: [".github/workflows/_js.yml"],
      platforms: ["js"],
      deploy: false,
    },
    {
      paths: [".github/workflows/_native.yml"],
      platforms: ["native"],
      deploy: false,
    },
    {
      paths: [".github/workflows/**", ".github/actions/**", "platform/ci/**", "platform/mise-tasks/**"],
      platforms: ["quality"],
      deploy: false,
    },
  ],

  deploy_control: {
    units: ["scheduler", "ha-bridge"],
    paths: [
      "solutions/scheduler/**",
      "projects/home/kubernetes/scheduler/**",
      "platform/deploy-rs/**",
      "platform/deploy/**",
    ],
  },

  units: [
    {
      id: "platform-deploy",
      platform: "bazel",
      title: "platform/deploy-rs (home-deploy CLI: render, env, oci, converge, state, preflight, assist-smoke)",
      paths: ["platform/deploy-rs/**"],
      bazel: {
        roots: ["//platform/deploy-rs"],
        test_targets: [
          "//platform/deploy-rs:unit_tests",
          "//platform/deploy-rs:clippy",
          "//platform/deploy-rs:rustfmt",
          "//platform/deploy-rs:parity",
        ],
        build_targets: ["//platform/deploy-rs/..."],
      },
    },
    {
      id: "voice-proxy",
      platform: "bazel",
      title: "solutions/voice-proxy (Rust TTS-safe OpenAI passthrough)",
      paths: ["solutions/voice-proxy/**"],
      bazel: {
        roots: ["//solutions/voice-proxy", "//packages/rust"],
        test_targets: [
          "//solutions/voice-proxy/crates/voice-proxy:unit_tests",
          "//solutions/voice-proxy/crates/voice-proxy:clippy",
          "//solutions/voice-proxy/crates/voice-proxy:rustfmt",
        ],
        build_targets: ["//solutions/voice-proxy/..."],
      },
    },
    {
      id: "agent-hub",
      platform: "bazel",
      title: "solutions/agent-hub (Rust contracts, guard, relay, connector and adapters)",
      paths: [
        "solutions/agent-hub/BUILD.bazel",
        "solutions/agent-hub/crates/**",
        "solutions/agent-hub/adapters/**",
        "solutions/agent-hub/testdata/**",
        "packages/proto/hub/**",
      ],
      bazel: {
        roots: [
          "//solutions/agent-hub",
          "//packages/proto/hub",
          "//packages/rust",
        ],
        test_targets: [
          "//solutions/agent-hub/adapters/t3-adapter:unit_tests",
          "//solutions/agent-hub/adapters/t3-adapter:signals_tests",
          "//solutions/agent-hub/adapters/t3-adapter:tasks_tests",
          "//solutions/agent-hub/adapters/t3-adapter:rustfmt",
          "//solutions/agent-hub/adapters/t3-adapter:clippy",
          "//packages/rust/windows-owner:unit_tests",
          "//solutions/agent-hub/crates/hub-connector-windows:unit_tests",
          "//solutions/agent-hub/crates/hub-connector-windows:rustfmt",
          "//solutions/agent-hub/crates/hub-connector-windows:clippy",
          "//solutions/agent-hub/crates/hub-connector:unit_tests",
          "//solutions/agent-hub/crates/hub-connector:forward_tests",
          "//solutions/agent-hub/crates/hub-connector:control_tests",
          "//solutions/agent-hub/crates/hub-connector:rustfmt",
          "//solutions/agent-hub/crates/hub-connector:clippy",
          "//solutions/agent-hub/crates/hub-guard:unit_tests",
          "//solutions/agent-hub/crates/hub-guard:adapter_tests",
          "//solutions/agent-hub/crates/hub-guard:chain_tests",
          "//solutions/agent-hub/crates/hub-guard:cli_tests",
          "//solutions/agent-hub/crates/hub-guard:control_tests",
          "//solutions/agent-hub/crates/hub-guard:enrolment_tests",
          "//solutions/agent-hub/crates/hub-guard:grants_tests",
          "//solutions/agent-hub/crates/hub-guard:protocol_tests",
          "//solutions/agent-hub/crates/hub-guard:standing_tests",
          "//solutions/agent-hub/crates/hub-guard:streams_tests",
          "//solutions/agent-hub/crates/hub-guard:rustfmt",
          "//solutions/agent-hub/crates/hub-guard:clippy",
          "//solutions/agent-hub/crates/hub-identity:attestation_tests",
          "//solutions/agent-hub/crates/hub-identity:file_tests",
          "//solutions/agent-hub/crates/hub-identity:join_tests",
          "//solutions/agent-hub/crates/hub-identity:rustfmt",
          "//solutions/agent-hub/crates/hub-identity:clippy",
          "//solutions/agent-hub/crates/hub-policy:unit_tests",
          "//solutions/agent-hub/crates/hub-policy:rustfmt",
          "//solutions/agent-hub/crates/hub-policy:clippy",
          "//solutions/agent-hub/crates/hub-protocol:unit_tests",
          "//solutions/agent-hub/crates/hub-protocol:rustfmt",
          "//solutions/agent-hub/crates/hub-protocol:clippy",
          "//solutions/agent-hub/crates/hub-testing:contract_tests",
          "//solutions/agent-hub/crates/hub-testing:fakes_tests",
          "//solutions/agent-hub/crates/hub-testing:rustfmt",
          "//solutions/agent-hub/crates/hub-testing:clippy",
          "//solutions/agent-hub/crates/hub-transport:unit_tests",
          "//solutions/agent-hub/crates/hub-transport:tls_tests",
          "//solutions/agent-hub/crates/hub-transport:link_tests",
          "//solutions/agent-hub/crates/hub-transport:tunnel_tests",
          "//solutions/agent-hub/crates/hub-transport:rustfmt",
          "//solutions/agent-hub/crates/hub-transport:clippy",
        ],
        build_targets: [
          "//solutions/agent-hub:images",
          "//solutions/agent-hub/crates/...",
          "//solutions/agent-hub/adapters/...",
        ],
      },
    },
    {
      id: "hub-relay",
      platform: "bazel",
      title: "solutions/agent-hub/crates/hub-relay (relay service) + home deployment",
      paths: [
        "solutions/agent-hub/BUILD.bazel",
        "solutions/agent-hub/crates/hub-relay/**",
      ],
      deploy: {
        builder: "bazel",
        target_root: "//solutions/agent-hub",
        images: ["hub-relay"],
        workloads: ["hub-relay"],
        namespace: "agent-hub",
      },
      rollback: {
        kind: "flux-pins",
        source: "DECISIONS 54 and projects/home/kubernetes/agent-hub/README.md",
      },
      bazel: {
        roots: ["//solutions/agent-hub/crates/hub-relay"],
        test_targets: [
          "//solutions/agent-hub/crates/hub-relay:unit_tests",
          "//solutions/agent-hub/crates/hub-relay:relay_tests",
          "//solutions/agent-hub/crates/hub-relay:attack_tests",
          "//solutions/agent-hub/crates/hub-relay:load_tests",
          "//solutions/agent-hub/crates/hub-relay:rustfmt",
          "//solutions/agent-hub/crates/hub-relay:clippy",
        ],
        build_targets: ["//solutions/agent-hub/crates/hub-relay/..."],
      },
    },
    {
      id: "agent-hub-e2e",
      platform: "bazel",
      title: "projects/home/e2e/agent-hub (attack and compatibility tests on loopback)",
      paths: [
        "projects/home/e2e/agent-hub/**",
        "solutions/agent-hub/crates/**",
        "solutions/agent-hub/adapters/**",
        "packages/proto/hub/**",
      ],
      bazel: {
        roots: ["//projects/home/e2e/agent-hub"],
        test_targets: [
          "//projects/home/e2e/agent-hub:adapter_tests",
          "//projects/home/e2e/agent-hub:closing_tests",
          "//projects/home/e2e/agent-hub:compat_tests",
          "//projects/home/e2e/agent-hub:fuzz_tests",
          "//projects/home/e2e/agent-hub:grants_tests",
          "//projects/home/e2e/agent-hub:limits_tests",
          "//projects/home/e2e/agent-hub:relay_attacker_tests",
          "//projects/home/e2e/agent-hub:restarts_tests",
          "//projects/home/e2e/agent-hub:rustfmt",
          "//projects/home/e2e/agent-hub:clippy",
        ],
        build_targets: ["//projects/home/e2e/agent-hub/..."],
      },
    },
    {
      id: "agent-hub-kotlin",
      platform: "android",
      title: "solutions/agent-hub/kotlin (messages and contract functions for Android)",
      paths: [
        "solutions/agent-hub/kotlin/**",
        "solutions/agent-hub/testdata/**",
        "packages/proto/hub/**",
      ],
      bazel: {
        roots: ["//solutions/agent-hub/kotlin"],
        test_targets: ["//solutions/agent-hub/kotlin:contract_test"],
        build_targets: ["//solutions/agent-hub/kotlin:hub_protocol"],
      },
    },
    {
      id: "hub-connector-windows",
      platform: "native",
      title: "solutions/agent-hub (Windows connector: programs, compile checks)",
      paths: [
        "solutions/agent-hub/crates/hub-connector/**",
        "solutions/agent-hub/crates/hub-connector-windows/**",
        "platform/bazel/windows/**",
        "platform/bazel/zig/**",
        "MODULE.bazel",
      ],
      bazel: {
        roots: ["//solutions/agent-hub/crates/hub-connector-windows"],
      },
      native: {
        workdir: "solutions/agent-hub/crates/hub-connector-windows",
        kind: "script",
        test: "./run-tests.sh",
        build: "./build.sh",
        artifacts: ["out/hub-connector.exe", "out/hub-connector-tray.exe"],
        checksums: "out/SHA256SUMS",
        publish: false,
      },
    },
    {
      id: "windows-owner",
      platform: "native",
      title: "packages/rust/windows-owner (tests on Windows)",
      paths: ["packages/rust/windows-owner/**", "platform/bazel/windows/**", "platform/bazel/zig/**", "MODULE.bazel"],
      bazel: {
        roots: ["//packages/rust/windows-owner"],
      },
      native: {
        workdir: "packages/rust/windows-owner",
        kind: "script",
        test: "./run-tests.sh",
        windows_test: "./test-windows.sh",
        build: "./build.sh",
        artifacts: ["out/owner-probe.exe", "out/system_tests.exe"],
        checksums: "out/SHA256SUMS",
        publish: false,
      },
    },
    {
      id: "agent-hub-windows",
      platform: "native",
      title: "solutions/agent-hub (guard and adapter on Windows)",
      paths: [
        "solutions/agent-hub/windows/**",
        "solutions/agent-hub/adapters/**",
        "solutions/agent-hub/crates/**",
        "packages/rust/windows-owner/**",
        "platform/bazel/windows/**",
        "platform/bazel/zig/**",
        "MODULE.bazel",
      ],
      bazel: {
        roots: [
          "//solutions/agent-hub/adapters/t3-adapter",
          "//solutions/agent-hub/crates/hub-guard",
          "//solutions/agent-hub/crates/hub-identity",
        ],
      },
      native: {
        workdir: "solutions/agent-hub/windows",
        kind: "script",
        test: "./run-tests.sh",
        windows_test: "./test-windows.sh",
        build: "./build.sh",
        artifacts: ["out/hub-guard.exe", "out/t3-adapter.exe", "out/tests.tar.gz"],
        checksums: "out/SHA256SUMS",
        publish: false,
      },
    },
    {
      id: "code-index",
      platform: "bazel",
      title: "solutions/code-index (Rust code search index)",
      paths: ["solutions/code-index/**"],
      bazel: {
        roots: ["//solutions/code-index"],
        test_targets: [
          "//solutions/code-index/crates/code-index-core:unit_tests",
          "//solutions/code-index/crates/code-index-core:clippy",
          "//solutions/code-index/crates/code-index-core:rustfmt",
          "//solutions/code-index/crates/code-index:unit_tests",
          "//solutions/code-index/crates/code-index:cli_tests",
          "//solutions/code-index/crates/code-index:clippy",
          "//solutions/code-index/crates/code-index:rustfmt",
        ],
        build_targets: ["//solutions/code-index/..."],
      },
    },
    {
      id: "code-index-release",
      platform: "native",
      title: "solutions/code-index (macOS arm64 and static Linux x86_64 programs, install script)",
      paths: ["solutions/code-index/**", "platform/bazel/zig/**", "MODULE.bazel"],
      bazel: {
        roots: ["//solutions/code-index"],
      },
      native: {
        workdir: "solutions/code-index",
        kind: "script",
        test: "./run-tests.sh",
        macos_test: "./test-macos.sh",
        build: "./build.sh",
        artifacts: ["out/code-index-darwin-arm64", "out/code-index-linux-x86_64"],
        checksums: "out/SHA256SUMS",
        publish_script: "solutions/code-index/publish-oci.sh",
        publish_repository: "ghcr.io/proflyder/code-index",
        publish_attest_glob: "code-index-*",
      },
    },
    {
      id: "health-exporter",
      platform: "bazel",
      title: "projects/home-assistant/deploy/health-exporter (runtime chart)",
      paths: ["projects/home-assistant/deploy/health-exporter/**"],
      bazel: {
        roots: [
          "//projects/home-assistant/deploy/health-exporter",
          "//packages/rust",
        ],
        test_targets: [
          "//projects/home-assistant/deploy/health-exporter/crates/health-exporter:unit_tests",
          "//projects/home-assistant/deploy/health-exporter/crates/health-exporter:binary_tests",
          "//projects/home-assistant/deploy/health-exporter/crates/health-exporter:clippy",
          "//projects/home-assistant/deploy/health-exporter/crates/health-exporter:rustfmt",
        ],
        build_targets: ["//projects/home-assistant/deploy/health-exporter/..."],
      },
    },
    {
      id: "scheduler",
      platform: "bazel",
      title: "solutions/scheduler (Rust service) + home deployment",
      paths: [
        "solutions/scheduler/**",
        "packages/proto/home/**",
        "projects/home/kubernetes/scheduler/BUILD.bazel",
        "platform/deploy/**",
        "platform/deploy-rs/**",
      ],
      deploy: {
        builder: "bazel",
        target_root: "//projects/home/kubernetes/scheduler",
        images: ["scheduler", "home-deploy"],
        workloads: ["scheduler"],
        namespace: "home-assistant",
      },
      rollback: {
        kind: "flux-pins",
        note:
          "For a windowed drill suspend the Flux Kustomization `app-ha-executors`, " +
          "then run deploy.sh. After a schema migration the older binary needs the " +
          "database copy from before it.",
        source: "DECISIONS 54/55 and projects/home/kubernetes/flux/README.md",
      },
      bazel: {
        roots: [
          "//solutions/scheduler",
          "//packages/rust",
          "//projects/home/kubernetes/scheduler",
        ],
        routing_roots: ["//solutions/scheduler"],
        test_targets: [
          "//packages/rust/home-app-auth:unit_tests",
          "//solutions/scheduler/crates/scheduler:unit_tests",
          "//solutions/scheduler/crates/scheduler:contract_tests",
          "//solutions/scheduler/crates/scheduler:go_database_test",
          "//solutions/scheduler/crates/scheduler:clippy",
          "//solutions/scheduler/crates/scheduler:rustfmt",
        ],
        build_targets: [
          "//solutions/scheduler/...",
          "//projects/home/kubernetes/scheduler/...",
        ],
      },
    },

    {
      id: "wakegrant",
      platform: "bazel",
      title: "solutions/wakegrant (Rust one-time logon grants) + home deployment",
      paths: [
        "solutions/wakegrant/**",
        "projects/home/kubernetes/wakegrant/**",
        "platform/deploy/**",
        "platform/deploy-rs/**",
      ],
      deploy: {
        builder: "bazel",
        target_root: "//solutions/wakegrant",
        images: ["wakegrant"],
        workloads: ["wakegrant"],
        namespace: "home-assistant",
      },
      rollback: {
        kind: "flux-pins",
        source: "DECISIONS 54 and projects/home/kubernetes/flux/README.md",
      },
      bazel: {
        roots: ["//solutions/wakegrant", "//packages/rust"],
        test_targets: [
          "//solutions/wakegrant/crates/wakegrant:unit_tests",
          "//solutions/wakegrant/crates/wakegrant:clippy",
          "//solutions/wakegrant/crates/wakegrant:rustfmt",
          "//packages/rust:clippy",
          "//packages/rust:rustfmt",
        ],
        build_targets: ["//solutions/wakegrant/..."],
      },
    },

    {
      id: "intercom",
      platform: "bazel",
      title: "solutions/intercom (Rust WebRTC signaling) + home deployment",
      paths: [
        "solutions/intercom/**",
        "projects/home/kubernetes/intercom/**",
        "platform/deploy/**",
        "platform/deploy-rs/**",
      ],
      deploy: {
        builder: "bazel",
        target_root: "//solutions/intercom",
        images: ["intercom"],
        workloads: ["intercom"],
        namespace: "home-assistant",
      },
      rollback: {
        kind: "flux-pins",
        note: "Stateless.",
        source: "DECISIONS 54 and projects/home/kubernetes/intercom/README.md",
      },
      bazel: {
        roots: [
          "//solutions/intercom",
          "//packages/rust",
          "//projects/home/kubernetes/intercom",
        ],
        test_targets: [
          "//solutions/intercom/crates/intercom:unit_tests",
          "//solutions/intercom/crates/intercom:integration_tests",
          "//solutions/intercom/crates/intercom:clippy",
          "//solutions/intercom/crates/intercom:rustfmt",
        ],
        build_targets: [
          "//solutions/intercom/...",
          "//projects/home/kubernetes/intercom/...",
        ],
      },
    },

    {
      id: "phone-push",
      platform: "bazel",
      title: "solutions/phone-push (Rust FCM HTTP v1 sender) + home deployment",
      paths: [
        "solutions/phone-push/**",
        "projects/home/kubernetes/phone-push/**",
        "platform/deploy/**",
        "platform/deploy-rs/**",
      ],
      deploy: {
        builder: "bazel",
        target_root: "//solutions/phone-push",
        images: ["phone-push"],
        workloads: ["phone-push"],
        namespace: "home-assistant",
      },
      rollback: {
        kind: "flux-pins",
        note: "Stateless.",
        source: "DECISIONS 54 and projects/home/kubernetes/phone-push/README.md",
      },
      bazel: {
        roots: [
          "//solutions/phone-push",
          "//packages/rust",
          "//projects/home/kubernetes/phone-push",
        ],
        test_targets: [
          "//solutions/phone-push/crates/phone-push:unit_tests",
          "//solutions/phone-push/crates/phone-push:sender_tests",
          "//solutions/phone-push/crates/phone-push:api_tests",
          "//solutions/phone-push/crates/phone-push:signal_api_tests",
          "//solutions/phone-push/crates/phone-push:clippy",
          "//solutions/phone-push/crates/phone-push:rustfmt",
        ],
        build_targets: [
          "//solutions/phone-push/...",
          "//projects/home/kubernetes/phone-push/...",
        ],
      },
    },

    {
      id: "agent-signal-contract",
      platform: "bazel",
      title: "agent signals from hub-relay through phone-push to the Android decoder",
      paths: [
        "solutions/phone-push/crates/**",
        "solutions/agent-hub/crates/hub-relay/src/signals.rs",
        "projects/mobile/android/features/push/api/src/main/kotlin/dev/proflyder/home/feature/push/AgentSignal.kt",
        "projects/mobile/android/features/push/impl/src/main/kotlin/dev/proflyder/home/feature/push/AgentSignals.kt",
      ],
      bazel: {
        roots: ["//solutions/phone-push/crates/phone-push"],
        test_targets: [
          "//solutions/phone-push/crates/phone-push:signal_contract_tests",
        ],
      },
    },

    {
      id: "secrets-gateway",
      platform: "bazel",
      title: "solutions/secrets-gateway (Rust owner-only OpenBao KV API) + home deployment",
      paths: [
        "solutions/secrets-gateway/**",
        "platform/deploy/**",
        "platform/deploy-rs/**",
      ],
      deploy: {
        builder: "bazel",
        target_root: "//solutions/secrets-gateway",
        images: ["secrets-gateway"],
        workloads: ["secrets-gateway"],
        namespace: "home-assistant",
      },
      rollback: {
        kind: "flux-pins",
        note: "Stateless.",
        source: "DECISIONS 54 and projects/home/kubernetes/secrets-gateway/README.md",
      },
      bazel: {
        roots: [
          "//solutions/secrets-gateway",
          "//packages/rust",
          "//projects/home/kubernetes/secrets-gateway",
        ],
        test_targets: [
          "//packages/rust/android-attestation:unit_tests",
          "//packages/rust/android-attestation:policy_tests",
          "//solutions/secrets-gateway/crates/secrets-gateway:unit_tests",
          "//solutions/secrets-gateway/crates/secrets-gateway:gateway_tests",
          "//solutions/secrets-gateway/crates/secrets-gateway:clippy",
          "//solutions/secrets-gateway/crates/secrets-gateway:rustfmt",
        ],
        build_targets: [
          "//solutions/secrets-gateway/...",
          "//projects/home/kubernetes/secrets-gateway/...",
        ],
      },
    },

    {
      id: "secrets-gateway-deploy",
      platform: "python",
      title: "projects/home/kubernetes/secrets-gateway (policy, manifests, device enrollment)",
      paths: [
        "projects/home/kubernetes/secrets-gateway/**",
        "platform/mise-tasks/admin/secrets-device-enroll.sh",
      ],
      python: {
        suites: ["projects/home/kubernetes/secrets-gateway"],
      },
    },

    {
      id: "currency-bot",
      platform: "bazel",
      title: "solutions/currency-bot (Rust Telegram currency bot) + home deployment",
      paths: [
        "solutions/currency-bot/**",
        "projects/home/kubernetes/currency-bot/**",
        "platform/deploy/**",
        "platform/deploy-rs/**",
      ],
      deploy: {
        builder: "bazel",
        target_root: "//solutions/currency-bot",
        images: ["currency-bot"],
        workloads: ["currency-bot"],
        namespace: "currency-bot",
      },
      rollback: {
        kind: "flux-pins",
        note:
          "`cloudflared` is pinned by a literal in versions.sh, so the same PR " +
          "rolls it back.",
        source: "DECISIONS 54 and projects/home/kubernetes/currency-bot/README.md",
      },
      bazel: {
        roots: ["//solutions/currency-bot", "//packages/rust"],
        test_targets: [
          "//solutions/currency-bot/crates/currency-bot:unit_tests",
          "//solutions/currency-bot/crates/currency-bot:clippy",
          "//solutions/currency-bot/crates/currency-bot:rustfmt",
          "//packages/rust:clippy",
          "//packages/rust:rustfmt",
        ],
        build_targets: ["//solutions/currency-bot/..."],
      },
    },

    {
      id: "mcp-gateway",
      platform: "bazel",
      title: "solutions/mcp-gateway (Rust MCP infra gateway) + home deployment",
      paths: [
        "solutions/mcp-gateway/**",
        "solutions/agent-host/crates/agent-work/**",
        "solutions/bb-home-dispatcher/contract/**",
        "projects/home/kubernetes/mcp-gateway/**",
        "platform/deploy/**",
        "platform/deploy-rs/**",
        "packages/rust/bb-targets/**",
        "packages/rust/home-telegram/**",
        "packages/rust/home-tls/**",
        "packages/rust/home-contracttest/**",
      ],
      deploy: {
        builder: "bazel",
        target_root: "//solutions/mcp-gateway",
        images: ["mcp-gateway"],
        workloads: ["mcp-gateway"],
        namespace: "home-assistant",
      },
      rollback: {
        kind: "flux-pins",
        note:
          "The catalog also comes from Git, so it returns with the same commit.",
        source: "projects/home/kubernetes/mcp-gateway/README.md (Rollback)",
      },
      bazel: {
        roots: ["//packages/rust", "//solutions/mcp-gateway"],
        test_targets: [
          "//packages/rust/bb-targets:unit_tests",
          "//solutions/mcp-gateway/crates/home-clients:unit_tests",
          "//packages/rust/home-telegram:unit_tests",
          "//packages/rust:clippy",
          "//packages/rust:rustfmt",
          "//solutions/mcp-gateway/crates/mcp-gateway:unit_tests",
          "//solutions/mcp-gateway/crates/mcp-gateway:contract_tests",
          "//solutions/mcp-gateway/crates/mcp-gateway:voice_tests",
          "//solutions/mcp-gateway/crates/mcp-gateway:deploy_contract_tests",
          "//solutions/mcp-gateway/crates/mcp-gateway:clippy",
          "//solutions/mcp-gateway/crates/mcp-gateway:rustfmt",
        ],
        build_targets: [
          "//packages/rust/...",
          "//solutions/mcp-gateway/...",
        ],
      },
    },

    {
      id: "ha-bridge",
      platform: "bazel",
      title: "solutions/ha-bridge (Rust home executor, ha-control and ha-scenario)",
      paths: [
        "solutions/ha-bridge/**",
        "packages/proto/home/**",
        "projects/home/kubernetes/scheduler/BUILD.bazel",
        "platform/deploy/**",
        "platform/deploy-rs/**",
      ],
      deploy: {
        builder: "bazel",
        target_root: "//projects/home/kubernetes/scheduler",
        images: ["ha-bridge", "ha-control", "ha-scenario"],
        workloads: ["ha-bridge", "ha-control", "ha-scenario"],
        namespace: "home-assistant",
      },
      rollback: {
        kind: "flux-pins",
        note:
          "Modes are Git state too. For a drill suspend the Flux Kustomization " +
          "`app-ha-executors`.",
        source: "DECISIONS 54 and projects/home/kubernetes/scheduler/README.md",
      },
      bazel: {
        roots: [
          "//solutions/ha-bridge",
          "//packages/rust",
          "//projects/home/kubernetes/scheduler",
        ],
        routing_roots: ["//solutions/ha-bridge"],
        test_targets: [
          "//solutions/ha-bridge/crates/ha-bridge:unit_tests",
          "//solutions/ha-bridge/crates/ha-bridge:golden_tests",
          "//solutions/ha-bridge/crates/ha-bridge:clippy",
          "//solutions/ha-bridge/crates/ha-bridge:rustfmt",
          "//packages/rust:clippy",
          "//packages/rust:rustfmt",
        ],
        build_targets: [
          "//solutions/ha-bridge/...",
          "//projects/home/kubernetes/scheduler/...",
        ],
      },
    },

    {
      id: "ble-gateway",
      platform: "bazel",
      title: "projects/station/ble-gateway + packages/rust (Rust host build, tests, fmt, clippy)",
      paths: ["projects/station/ble-gateway/**"],
      bazel: {
        roots: ["//projects/station/ble-gateway", "//packages/rust"],
        test_targets: [
          "//projects/station/ble-gateway:clippy",
          "//projects/station/ble-gateway:rustfmt",
          "//projects/station/ble-gateway/crates/ble-gateway:ble_gateway_unit_tests",
          "//packages/rust:clippy",
          "//packages/rust:rustfmt",
          "//packages/rust/home-config:unit_tests",
          "//packages/rust/home-contracttest:unit_tests",
          "//packages/rust/home-http:unit_tests",
          "//packages/rust/home-probe:unit_tests",
          "//packages/rust/home-runtime:unit_tests",
          "//packages/rust/home-secret:unit_tests",
          "//packages/rust/home-sqlite:unit_tests",
          "//packages/rust/home-telemetry:unit_tests",
          "//packages/rust/wakegrant-protocol:protocol_tests"
        ],
        build_targets: [
          "//projects/station/ble-gateway/...",
          "//packages/rust/...",
        ],
      },
    },

    {
      id: "proto",
      platform: "bazel",
      title: "packages/proto (home.v1 and hub schemas; Rust code is committed in home-proto and hub-protocol)",
      paths: ["packages/proto/**"],
      bazel: {
        roots: ["//packages/proto", "//packages/rust/home-proto"],
        test_targets: ["//packages/rust/home-proto:unit_tests"],
        build_targets: ["//packages/proto/..."],
      },
    },

    {
      id: "android-app",
      platform: "android",
      title: "projects/mobile/android (Home client: APK, APK checks, distribution build)",
      paths: ["projects/mobile/android/**"],
      bazel: {
        roots: ["//projects/mobile/android"],
        test_targets: [
          "//projects/mobile/android/app:apk_abi_test",
          "//projects/mobile/android/app:apk_app_distribution_test",
          "//projects/mobile/android/app:apk_manifest_test",
          "//projects/mobile/android/app:apk_network_inspection_test",
          "//projects/mobile/android/app:apk_runtime_closure_test",
        ],
        build_targets: ["//projects/mobile/android:app"],
        release: true,
        sdk_packages: ["cmdline-tools;23.0", "ndk;28.2.13676358"],
      },
    },

    {
      id: "android-app-tests",
      platform: "android",
      title: "projects/mobile/android (Home client: unit and Robolectric tests)",
      paths: ["projects/mobile/android/**"],
      bazel: {
        roots: ["//projects/mobile/android"],
        test_targets: ["//projects/mobile/android:android_tests"],
        sdk_packages: ["cmdline-tools;23.0", "ndk;28.2.13676358"],
      },
    },

    {
      id: "android-app-lint",
      platform: "android",
      title: "projects/mobile/android (Home client: Android Lint and detekt)",
      paths: ["projects/mobile/android/**"],
      bazel: {
        roots: ["//projects/mobile/android"],
        test_targets: [
          "//projects/mobile/android:android_lint",
          "//projects/mobile/android:detekt",
        ],
        sdk_packages: ["cmdline-tools;23.0", "ndk;28.2.13676358"],
      },
    },

    {
      id: "kotlin-shared",
      platform: "android",
      title: "packages/kotlin (shared Kotlin libraries)",
      paths: ["packages/kotlin/**"],
      bazel: {
        roots: ["//packages/kotlin"],
        test_targets: [
          "//packages/kotlin/core:core_test",
          "//packages/kotlin/core:operation_test",
        ],
      },
    },

    {
      id: "bulb",
      platform: "bazel",
      title: "solutions/bulb (Rust music-visualization core, C ABI, tests, fmt, clippy)",
      paths: [
        "solutions/bulb/*",
        "solutions/bulb/src/**",
        "solutions/bulb/include/**",
        "solutions/bulb/shaders/**",
        "solutions/bulb/tests/**",
        "solutions/bulb/web/**",
        "solutions/bulb/wallpaper/**",
      ],
      bazel: {
        roots: ["//solutions/bulb"],
        test_targets: [
          "//solutions/bulb:unit_tests",
          "//solutions/bulb:motion_tests",
          "//solutions/bulb:conformance_tests",
          "//solutions/bulb:abi_test",
          "//solutions/bulb:clippy",
          "//solutions/bulb:rustfmt",
        ],
        build_targets: ["//solutions/bulb:all"],
      },
    },

    {
      id: "bulb-engine",
      platform: "bazel",
      title: "solutions/bulb/engine (wallpaper engine core, Bulb wallpaper, packages, HUD, snapshot, desktop hosts)",
      paths: [
        "packages/rust/release-provenance/**",
        "solutions/bulb/engine/**",
        "solutions/bulb/Cargo.toml",
        "solutions/bulb/BUILD.bazel",
        "solutions/bulb/src/**",
        "solutions/bulb/include/**",
        "solutions/bulb/shaders/**",
        "solutions/bulb/tests/fixtures/**",
        "solutions/bulb/android/src/main/assets/**",
      ],
      bazel: {
        roots: ["//packages/rust/release-provenance", "//solutions/bulb/engine"],
        test_targets: [
          "//packages/rust/release-provenance:unit_tests",
          "//solutions/bulb/engine:unit_tests",
          "//solutions/bulb/engine:snapshot_test",
          "//solutions/bulb/engine:clippy",
          "//solutions/bulb/engine:rustfmt",
          "//solutions/bulb/engine/core:unit_tests",
          "//solutions/bulb/engine/core:package_test",
          "//solutions/bulb/engine/core:clippy",
          "//solutions/bulb/engine/core:rustfmt",
          "//solutions/bulb/engine/wallpapers/bulb:unit_tests",
          "//solutions/bulb/engine/wallpapers/bulb:clippy",
          "//solutions/bulb/engine/wallpapers/bulb:rustfmt",
        ],
        build_targets: ["//solutions/bulb/engine:bulb-engine"],
      },
    },

    {
      id: "bulb-engine-windows",
      platform: "native",
      title: "solutions/bulb/engine (Windows bulb-engine.exe, Windows and macOS compile checks)",
      paths: [
        "packages/rust/release-provenance/**",
        "solutions/bulb/engine/**",
        "solutions/bulb/Cargo.toml",
        "solutions/bulb/BUILD.bazel",
        "solutions/bulb/src/**",
        "solutions/bulb/include/**",
        "solutions/bulb/shaders/**",
        "solutions/bulb/tests/fixtures/**",
        "platform/bazel/windows/**",
        "platform/bazel/zig/**",
        "MODULE.bazel",
      ],
      bazel: {
        roots: ["//solutions/bulb/engine"],
      },
      native: {
        workdir: "solutions/bulb/engine",
        kind: "script",
        test: "./check-platforms.sh",
        build: "./build-windows.sh",
        artifacts: ["out/bulb-engine.exe"],
        checksums: "out/SHA256SUMS",
        publish_script: "solutions/bulb/engine/publish-oci.sh",
        publish_repository: "ghcr.io/proflyder/bulb-engine-windows",
        publish_attest_glob: "bulb-engine.exe",
      },
    },

    {
      id: "bulb-android",
      platform: "android",
      title: "solutions/bulb/android (Bulb Android library, JNI bridge built from source)",
      paths: [
        "solutions/bulb/android/**",
        "solutions/bulb/Cargo.toml",
        "solutions/bulb/BUILD.bazel",
        "solutions/bulb/src/**",
        "solutions/bulb/include/**",
        "solutions/bulb/shaders/**",
      ],
      bazel: {
        roots: ["//solutions/bulb/android"],
        test_targets: [
          "//solutions/bulb/android:jni_test",
          "//solutions/bulb/android:apk_test",
        ],
        build_targets: ["//solutions/bulb/android:bulb"],
        sdk_packages: ["cmdline-tools;23.0", "ndk;28.2.13676358"],
      },
    },

    {
      id: "pulsar-bazel",
      platform: "bazel",
      title: "projects/station/pulsar (Rust host build, tests, fmt, clippy)",
      paths: [
        "projects/station/pulsar/satellite/**",
        "projects/station/pulsar/installer/**",
        "projects/station/pulsar/tools/station.sh",
        "projects/station/pulsar/tools/BUILD.bazel",
      ],
      bazel: {
        roots: ["//projects/station/pulsar"],
        test_targets: [
          "//projects/station/pulsar/satellite:clippy",
          "//projects/station/pulsar/satellite:rustfmt",
          "//projects/station/pulsar/satellite:bt_ownership_test",
          "//projects/station/pulsar/satellite/crates/...",
          "//projects/station/pulsar/installer:unit_tests",
          "//projects/station/pulsar/installer:clippy",
          "//projects/station/pulsar/installer:rustfmt",
        ],
        build_targets: ["//projects/station/pulsar/..."],
      },
    },

    {
      id: "ha-config-sync",
      platform: "bazel",
      title: "solutions/ha-config-sync (Rust HA config delivery) + ha-voice image",
      paths: [
        "solutions/ha-config-sync/**",
        "packages/rust/forced-ssh/**",
        "projects/home-assistant/ha-voice/**",
        "projects/home/kubernetes/ha-config-sync/**",
        "platform/bazel/oci/**",
      ],
      deploy: {
        builder: "bazel",
        target_root: "//projects/home/kubernetes/ha-config-sync",
        images: ["ha-config-sync"],
        workloads: ["ha-config-sync"],
        namespace: "home-assistant",
      },
      rollback: {
        kind: "flux-pins",
        note:
          "The image carries the ha-voice file set, so the previous set returns " +
          "with it. The agent and the SSH key on HAOS stay as they are.",
        source: "projects/home/kubernetes/ha-config-sync/README.md (Rollback)",
      },
      bazel: {
        roots: [
          "//solutions/ha-config-sync",
          "//packages/rust/forced-ssh",
          "//projects/home/kubernetes/ha-config-sync",
        ],
        test_targets: [
          "//solutions/ha-config-sync/crates/ha-config-sync:unit_tests",
          "//solutions/ha-config-sync/crates/ha-config-sync:agent_tests",
          "//solutions/ha-config-sync/crates/ha-config-sync:clippy",
          "//solutions/ha-config-sync/crates/ha-config-sync:rustfmt",
          "//packages/rust/forced-ssh:unit_tests",
          "//packages/rust/forced-ssh:clippy",
          "//packages/rust/forced-ssh:rustfmt",
        ],
        build_targets: [
          "//solutions/ha-config-sync/...",
          "//packages/rust/forced-ssh/...",
          "//projects/home/kubernetes/ha-config-sync/...",
        ],
      },
    },

    {
      id: "ha-config-sync-deploy",
      platform: "python",
      title: "projects/home/kubernetes/ha-config-sync (manifest/alerts contract)",
      paths: ["projects/home/kubernetes/ha-config-sync/**"],
      python: {
        suites: ["projects/home/kubernetes/ha-config-sync"],
      },
    },

    {
      id: "ha-voice",
      platform: "python",
      title: "projects/home-assistant/ha-voice",
      paths: [
        "projects/home-assistant/ha-voice/**",
        "projects/home-assistant/ha-voice/README.md",
      ],
      python: {
        suites: ["projects/home-assistant/ha-voice"],
      },
    },

    {
      id: "agent-host-deploy",
      platform: "python",
      title: "projects/home/kubernetes/agent-host (instance chart, Flux base, work and personal overlays)",
      paths: [
        "projects/home/kubernetes/agent-host/chart/**",
        "projects/home/kubernetes/agent-host/flux/**",
        "projects/home/kubernetes/agent-host/work/**",
        "projects/home/kubernetes/agent-host/personal/**",
        "projects/home/kubernetes/agent-host/README.md",
        "projects/home/kubernetes/mcp-gateway/manifests/bb-targets.yaml",
      ],
      python: {
        suites: ["projects/home/kubernetes/agent-host/chart"],
      },
    },

    {
      id: "voice-runtime",
      platform: "python",
      title: "projects/home-assistant/deploy (runtime chart: STT/TTS, voice-proxy, health exporter)",
      paths: [
        "projects/home-assistant/deploy/**",
        "projects/home-assistant/deploy/README.md",
        "solutions/voice-proxy/**",
        "solutions/voice-proxy/README.md",
        "platform/deploy/**",
        "platform/deploy-rs/**",
      ],
      bazel: {
        roots: [
          "//solutions/voice-proxy",
          "//projects/home-assistant/deploy/health-exporter",
        ],
      },
      deploy: {
        builder: "bazel",
        bazel_images: {
          "voice-proxy": "//solutions/voice-proxy",
          "health-exporter": "//projects/home-assistant/deploy/health-exporter",
        },
        images: ["voice-proxy", "health-exporter"],
        workloads: ["voice-proxy"],
        namespace: "home-assistant",
      },
      rollback: {
        kind: "flux-pins",
        source: "docs/KUBERNETES-OPERATIONS.md (voice-proxy and health exporter autodeploy)",
        note:
          "`HelmRelease/runtime` returns to the previous revision by itself when " +
          "an upgrade or its smoke hook fails.",
      },
      python: {
        suites: ["projects/home-assistant/deploy"],
      },
    },

    {
      id: "proxmox",
      platform: "python",
      title: "projects/home/proxmox (+ vpn, wifi-uplink)",
      paths: ["projects/home/proxmox/**"],
      python: {
        suites: [
          "projects/home/proxmox",
          "projects/home/proxmox/vpn",
          "projects/home/proxmox/wifi-uplink",
        ],
      },
    },

    {
      id: "windows-pc",
      platform: "python",
      title: "projects/home/windows-pc (komp power) + logon provider contracts",
      paths: [
        "projects/home/windows-pc/**",
        "solutions/windows-logon-provider/**",
        "solutions/windows-logon-provider/README.md",
        "packages/rust/release-provenance/src/lib.rs",
        "solutions/bulb/engine/core/src/update.rs",
        "solutions/bulb/engine/src/main.rs",
      ],
      python: {
        suites: ["projects/home/windows-pc", "solutions/windows-logon-provider"],
      },
    },

    {
      id: "home-backup",
      platform: "python",
      title: "projects/home/backup (offsite restic, PVE vzdump metrics, T3 copies)",
      paths: ["projects/home/backup/**"],
      python: {
        suites: [
          "projects/home/backup/offsite",
          "projects/home/backup/pve",
          "projects/home/backup/t3",
        ],
      },
    },

    {
      id: "home-observability",
      platform: "python",
      title: "projects/home/kubernetes/observability (backup alerts)",
      paths: ["projects/home/kubernetes/observability/**"],
      python: {
        suites: ["projects/home/kubernetes/observability"],
      },
    },

    {
      id: "station-scripts",
      platform: "python",
      title: "projects/station/scripts",
      paths: ["projects/station/scripts/**"],
      python: {
        suites: ["projects/station/scripts"],
      },
    },

    {
      id: "station-tools",
      platform: "python",
      title: "projects/station/tools (voice-recorder, wakeword-personalize, root kit, station-audit)",
      paths: ["projects/station/tools/**", "projects/station/manifest.yaml"],
      python: {
        suites: [
          "projects/station/tools",
          "projects/station/tools/voice-recorder",
          "projects/station/tools/wakeword-personalize",
        ],
        compile: ["projects/station/tools/quasar-root-kit"],
      },
    },

    {
      id: "pulsar-tools",
      platform: "python",
      title: "projects/station/pulsar/tools (firmware deploy through HA, publish script, device checks)",
      paths: ["projects/station/pulsar/tools/**", "projects/station/pulsar/publish-oci.sh"],
      python: {
        suites: ["projects/station/pulsar/tools"],
      },
    },

    {
      id: "home-e2e",
      platform: "python",
      title: "projects/home/e2e (local process smoke, read-only)",
      paths: ["projects/home/e2e/**"],
      python: {
        compile: ["projects/home/e2e"],
      },
    },

    {
      id: "ha-e2e",
      platform: "python",
      title: "projects/home-assistant/e2e (live HA and assistant scripts)",
      paths: ["projects/home-assistant/e2e/**"],
      python: {
        compile: ["projects/home-assistant/e2e"],
      },
    },

    {
      id: "ha-tools",
      platform: "python",
      title: "projects/home-assistant/tools (tts-lab)",
      paths: ["projects/home-assistant/tools/**"],
      python: {
        compile: ["projects/home-assistant/tools/tts-lab"],
      },
    },

    {
      id: "station-e2e",
      platform: "python",
      title: "projects/station/e2e (live gateway checks)",
      paths: ["projects/station/e2e/**"],
      python: {
        compile: ["projects/station/e2e"],
      },
    },

    {
      id: "scheduler-deploy",
      platform: "python",
      title: "projects/home/kubernetes/scheduler (deploy control regression)",
      paths: ["projects/home/kubernetes/scheduler/**"],
      python: {
        compile: ["projects/home/kubernetes/scheduler"],
      },
    },

    {
      id: "wakegrant-deploy",
      platform: "python",
      title: "projects/home/kubernetes/wakegrant (manifest contract)",
      paths: ["projects/home/kubernetes/wakegrant/**"],
      python: {
        suites: ["projects/home/kubernetes/wakegrant"],
      },
    },

    {
      id: "agent-hub-deploy",
      platform: "python",
      title: "projects/home/kubernetes/agent-hub (relay manifests and firewall)",
      paths: ["projects/home/kubernetes/agent-hub/**"],
      python: {
        suites: ["projects/home/kubernetes/agent-hub"],
      },
    },

    {
      id: "mcp-gateway-deploy",
      platform: "python",
      title: "projects/home/kubernetes/mcp-gateway (catalog/RBAC/manifest contract)",
      paths: [
        "projects/home/kubernetes/mcp-gateway/**",
      ],
      python: {
        suites: ["projects/home/kubernetes/mcp-gateway"],
      },
    },

    {
      id: "home-admin-scripts",
      platform: "python",
      title: "projects/home/kubernetes (admin scripts, host firewalls)",
      paths: [
        "projects/home/kubernetes/test_*.py",
        "projects/home/kubernetes/apply-runtime.sh",
        "projects/home/kubernetes/cloudflare_dns.py",
        "projects/home/kubernetes/currency-bot/nft/**",
        "projects/home/kubernetes/external-secrets/deploy.sh",
        "projects/home/kubernetes/ha-config-sync/bootstrap.sh",
        "projects/home/kubernetes/openbao/deploy.sh",
        "projects/home/kubernetes/openbao/verify.sh",
        "projects/home/kubernetes/voice-firewall/**",
        "projects/home/cloudflare/heartbeat/deploy.sh",
      ],
      python: {
        suites: ["projects/home/kubernetes"],
      },
    },

    {
      id: "kubernetes-ingress",
      platform: "python",
      title: "projects/home/kubernetes/ingress (Traefik/cert-manager templates)",
      paths: ["projects/home/kubernetes/ingress/**"],
      python: {
        suites: ["projects/home/kubernetes/ingress"],
        compile: ["projects/home/kubernetes/ingress"],
      },
    },

    {
      id: "openbao",
      platform: "python",
      title: "projects/home/kubernetes/openbao (config, CI OIDC secret hand-off)",
      paths: [
        "projects/home/kubernetes/openbao/**",
        "projects/home/kubernetes/secrets-gateway/policy.hcl",
        "projects/home/kubernetes/secrets-gateway/manifests/deny.json",
      ],
      python: {
        suites: ["projects/home/kubernetes/openbao"],
      },
    },

    {
      id: "workstation",
      platform: "python",
      title: "platform/workstation (mise tasks, OpenBao secrets CLI, catalog)",
      paths: ["platform/workstation/**", "docs/SECRETS.md"],
      python: {
        suites: ["platform/workstation"],
      },
    },

    {
      id: "nexus-deploy",
      platform: "python",
      title: "projects/home/kubernetes/nexus (artifact cache manifests/provisioning contract)",
      paths: ["projects/home/kubernetes/nexus/**"],
      python: {
        suites: ["projects/home/kubernetes/nexus"],
      },
    },

    {
      id: "station-updater",
      platform: "python",
      title: "projects/home/kubernetes/station-updater (in-cluster Pulsar installer through HA)",
      paths: ["projects/home/kubernetes/station-updater/**"],
      python: {
        suites: ["projects/home/kubernetes/station-updater"],
      },
    },

    {
      id: "flux-deploy",
      platform: "python",
      title: "projects/home/kubernetes/flux (GitOps toolkit/bootstrap/substitution contract)",
      paths: [
        "projects/home/kubernetes/flux/**",
        "projects/home/kubernetes/flux/README.md",
        "docs/SECRETS.md",
        "projects/home/kubernetes/nexus/**",
        "projects/home/kubernetes/external-secrets/**",
        "projects/home/kubernetes/ingress/**",
        "projects/home/kubernetes/observability/**",
        "projects/home/kubernetes/vaultwarden/**",
        "projects/home/kubernetes/agent-hub/manifests/**",
        "projects/home/kubernetes/wakegrant/manifests/**",
        "projects/home/kubernetes/intercom/manifests/**",
        "projects/home/kubernetes/secrets-gateway/manifests/**",
        "projects/home/kubernetes/currency-bot/manifests/**",
        "projects/home/kubernetes/mcp-gateway/manifests/**",
        "projects/home/kubernetes/scheduler/manifests/**",
        "projects/home-assistant/deploy/flux/**",
        "projects/home-assistant/deploy/chart/**",
      ],
      python: {
        suites: ["projects/home/kubernetes/flux"],
      },
    },

    {
      id: "vaultwarden",
      platform: "python",
      title: "projects/home/kubernetes/vaultwarden (password manager, admin deploy)",
      paths: [
        "projects/home/kubernetes/vaultwarden/**",
        "projects/home/kubernetes/cloudflare_dns.py",
      ],
      python: {
        suites: ["projects/home/kubernetes/vaultwarden"],
      },
    },

    {
      id: "external-secrets",
      platform: "python",
      title: "projects/home/kubernetes/external-secrets (OpenBao wiring)",
      paths: [
        "projects/home/kubernetes/external-secrets/**",
        "projects/home/kubernetes/scheduler/manifests/external-secrets.yaml",
        "projects/home/kubernetes/secrets-gateway/manifests/external-secrets.yaml",
        "projects/home/kubernetes/ingress/routes/external-secret-cloudflare.yaml",
        "projects/home/kubernetes/observability/manifests/external-secret-grafana-admin.yaml",
        "projects/home/kubernetes/observability/manifests/external-secret-alertmanager-telegram.yaml",
        "projects/home/kubernetes/currency-bot/manifests/external-secrets.yaml",
        "projects/home/kubernetes/mcp-gateway/manifests/external-secrets.yaml",
        "projects/home/kubernetes/wakegrant/manifests/external-secrets.yaml",
        "projects/home/kubernetes/vaultwarden/manifests/external-secrets.yaml",
        "projects/home/kubernetes/nexus/manifests/external-secrets.yaml",
        "projects/home/kubernetes/flux/external-secrets.yaml",
      ],
      python: {
        suites: ["projects/home/kubernetes/external-secrets"],
      },
    },

    {
      id: "heartbeat",
      platform: "js",
      title: "solutions/heartbeat (Cloudflare Worker dead-man switch)",
      paths: ["solutions/heartbeat/**", "projects/home/cloudflare/heartbeat/**"],
      js: {
        tests: ["solutions/heartbeat/src"],
      },
    },

    {
      id: "bb-home-dispatcher",
      platform: "js",
      title: "solutions/bb-home-dispatcher (bb home dispatcher plugin)",
      paths: ["solutions/bb-home-dispatcher/**"],
      js: {
        tests: ["solutions/bb-home-dispatcher/tests"],
      },
    },

    {
      id: "bb-profiles",
      platform: "js",
      title: "solutions/bb-profiles (bb work/personal profiles plugin)",
      paths: ["solutions/bb-profiles/**"],
      js: {
        tests: ["solutions/bb-profiles/tests"],
        typecheck: "solutions/bb-profiles",
      },
    },

    {
      id: "agent-host",
      platform: "bazel",
      title: "solutions/agent-host (Rust assistant host over a CLI agent) + instance deployments",
      paths: [
        "solutions/agent-host/**",
        "projects/home/kubernetes/agent-host/**",
        "solutions/agent-hub/crates/hub-connector/**",
        "solutions/agent-hub/crates/hub-identity/**",
        "solutions/agent-hub/crates/hub-protocol/**",
        "solutions/agent-hub/crates/hub-transport/**",
        "packages/rust/android-attestation/**",
        "projects/home/kubernetes/mcp-gateway/manifests/bb-targets.yaml",
        "packages/rust/bb-targets/**",
        "platform/bazel/oci/**",
      ],
      deploy: {
        builder: "bazel",
        target_root: "//solutions/agent-host",
        images: ["agent-host"],
        workloads: ["agent-host-work"],
        namespace: "agent-host-work",
      },
      rollback: {
        kind: "flux-pins",
        note:
          "The HelmRelease returns to the previous revision by itself when its " +
          "smoke hook fails. The PVC keeps sessions across rollbacks.",
        source: "projects/home/kubernetes/agent-host/README.md",
      },
      bazel: {
        roots: ["//solutions/agent-host", "//packages/rust"],
        test_targets: [
          "//solutions/agent-host/crates/agent-host:unit_tests",
          "//solutions/agent-host/crates/agent-host:runner_tests",
          "//solutions/agent-host/crates/agent-host:api_tests",
          "//solutions/agent-host/crates/agent-host:telegram_tests",
          "//solutions/agent-host/crates/agent-host:voice_spawn_tests",
          "//solutions/agent-host/crates/agent-host:agent_work_tests",
          "//solutions/agent-host/crates/agent-work:unit_tests",
          "//solutions/agent-host/crates/agent-work:clippy",
          "//solutions/agent-host/crates/agent-work:rustfmt",
          "//solutions/agent-host/crates/agent-work-hub:unit_tests",
          "//solutions/agent-host/crates/agent-work-hub:guard_tests",
          "//solutions/agent-host/crates/agent-work-hub:clippy",
          "//solutions/agent-host/crates/agent-work-hub:rustfmt",
          "//solutions/agent-host/crates/agent-host:workspace_tests",
          "//solutions/agent-host/crates/agent-host:clippy",
          "//solutions/agent-host/crates/agent-host:rustfmt",
        ],
        build_targets: ["//solutions/agent-host/...", "//solutions/agent-host:agent-host_image"],
      },
    },

    {
      id: "home-node",
      platform: "bazel",
      title: "projects/home/node (agent nodes: Linux and Mac installers, egress proxy, Git tokens)",
      paths: [
        "projects/home/node/**",
        "projects/home/backup/t3/receive.py",
        "projects/home/e2e/owner-node/**",
        "packages/rust/android-attestation/**",
        "packages/rust/release-provenance/**",
      ],
      bazel: {
        roots: ["//projects/home/node", "//projects/home/e2e/owner-node", "//packages/rust/release-provenance"],
        test_targets: [
          "//projects/home/node/crates/owner-node:unit_tests",
          "//projects/home/node/crates/owner-node:clippy",
          "//projects/home/node/crates/owner-node:rustfmt",
          "//projects/home/node/crates/node-admin:unit_tests",
          "//projects/home/node/crates/node-admin:clippy",
          "//projects/home/node/crates/node-admin:rustfmt",
          "//projects/home/node/crates/node-egress:unit_tests",
          "//projects/home/node/crates/node-egress:clippy",
          "//projects/home/node/crates/node-egress:rustfmt",
          "//projects/home/node/crates/node-gitcred:unit_tests",
          "//projects/home/node/crates/node-gitcred:clippy",
          "//projects/home/node/crates/node-gitcred:rustfmt",
          "//projects/home/node/crates/node-launcher:clippy",
          "//projects/home/node/crates/node-launcher:rustfmt",
          "//projects/home/node/crates/node-release:unit_tests",
          "//projects/home/node/crates/node-release:archive_test",
          "//projects/home/node/crates/node-release:pack_test",
          "//projects/home/node/crates/node-release:stage_test",
          "//projects/home/node/crates/node-release:supply_test",
          "//projects/home/node/crates/node-release:clippy",
          "//projects/home/node/crates/node-release:rustfmt",
          "//projects/home/node/crates/node-testing:clippy",
          "//projects/home/node/crates/node-testing:rustfmt",
          "//projects/home/node/crates/thread-backup:unit_tests",
          "//projects/home/node/crates/thread-backup:clippy",
          "//projects/home/node/crates/thread-backup:rustfmt",
          "//projects/home/e2e/owner-node:owner_node_tests",
          "//projects/home/e2e/owner-node:clippy",
          "//projects/home/e2e/owner-node:rustfmt",
        ],
        build_targets: ["//projects/home/node/...", "//projects/home/e2e/owner-node/..."],
      },
    },
    {
      id: "node-bundle",
      platform: "native",
      title: "projects/home/node (bundle of the agent node, static Linux x86_64 programs)",
      paths: [
        "projects/home/node/**",
        "packages/proto/hub/**",
        "packages/rust/android-attestation/**",
        "packages/rust/release-provenance/**",
        "solutions/agent-hub/adapters/t3-adapter/**",
        "solutions/agent-hub/crates/hub-guard/**",
        "solutions/agent-hub/crates/hub-identity/**",
        "solutions/agent-hub/crates/hub-policy/**",
        "solutions/agent-hub/crates/hub-protocol/**",
        "solutions/agent-hub/crates/hub-transport/**",
        "platform/bazel/zig/**",
        "MODULE.bazel",
      ],
      bazel: {
        roots: [
          "//projects/home/node",
          "//solutions/agent-hub/adapters/t3-adapter",
          "//solutions/agent-hub/crates/hub-guard",
        ],
      },
      native: {
        workdir: "projects/home/node",
        kind: "script",
        test: "./run-tests.sh",
        build: "./build.sh",
        artifacts: ["out/release/node-bundle.tar.gz", "out/release/node-admin"],
        checksums: "out/release/SHA256SUMS",
        publish_script: "projects/home/node/publish-oci.sh",
        publish_repository: "ghcr.io/proflyder/node-bundle",
        publish_attest_glob: "node-*",
      },
    },
    {
      id: "mac-node-bundle",
      platform: "native",
      title: "projects/home/node (bundle of a Mac node, macOS arm64 programs)",
      paths: [
        "projects/home/node/**",
        "projects/home/backup/t3/receive.py",
        "projects/home/e2e/owner-node/**",
        "projects/home/e2e/agent-hub/src/**",
        "packages/proto/hub/**",
        "packages/rust/android-attestation/**",
        "packages/rust/release-provenance/**",
        "solutions/agent-hub/adapters/t3-adapter/**",
        "solutions/agent-hub/crates/hub-guard/**",
        "solutions/agent-hub/crates/hub-identity/**",
        "solutions/agent-hub/crates/hub-policy/**",
        "solutions/agent-hub/crates/hub-protocol/**",
        "solutions/agent-hub/crates/hub-transport/**",
        "platform/bazel/zig/**",
        "MODULE.bazel",
      ],
      bazel: {
        roots: [
          "//projects/home/node",
          "//projects/home/e2e/owner-node",
          "//solutions/agent-hub/adapters/t3-adapter",
          "//solutions/agent-hub/crates/hub-guard",
        ],
      },
      native: {
        workdir: "projects/home/node",
        kind: "script",
        test: "./run-tests.sh",
        macos_test: "./test-macos.sh",
        build: "./build.sh darwin-arm64",
        artifacts: ["out/release/mac-node-bundle.tar.gz", "out/release/mac-node", "out/release/checks.tar.gz"],
        checksums: "out/release/SHA256SUMS",
        publish_script: "projects/home/node/publish-oci.sh",
        publish_repository: "ghcr.io/proflyder/mac-node-bundle",
        publish_attest_glob: "mac-node*",
      },
    },
    {
      id: "windows-node-bundle",
      platform: "native",
      title: "projects/home/node (bundle of a Windows node, x64 programs)",
      paths: [
        "projects/home/node/**",
        "projects/home/e2e/owner-node/**",
        "projects/home/e2e/agent-hub/src/**",
        "packages/proto/hub/**",
        "packages/rust/android-attestation/**",
        "packages/rust/release-provenance/**",
        "packages/rust/windows-owner/**",
        "solutions/agent-hub/adapters/t3-adapter/**",
        "solutions/agent-hub/crates/hub-guard/**",
        "solutions/agent-hub/crates/hub-identity/**",
        "solutions/agent-hub/crates/hub-policy/**",
        "solutions/agent-hub/crates/hub-protocol/**",
        "solutions/agent-hub/crates/hub-relay/**",
        "solutions/agent-hub/crates/hub-transport/**",
        "platform/bazel/windows/**",
        "platform/bazel/zig/**",
        "MODULE.bazel",
      ],
      bazel: {
        roots: [
          "//projects/home/node",
          "//projects/home/e2e/owner-node",
          "//solutions/agent-hub/adapters/t3-adapter",
          "//solutions/agent-hub/crates/hub-guard",
        ],
      },
      native: {
        workdir: "projects/home/node",
        kind: "script",
        test: "./windows/run-tests.sh",
        windows_test: "./windows/test-windows.sh",
        build: "./build.sh win32-x64",
        artifacts: [
          "out/release/windows-node-bundle.tar.gz",
          "out/release/windows-node.exe",
          "out/release/checks.tar.gz",
        ],
        checksums: "out/release/SHA256SUMS",
        publish_script: "projects/home/node/publish-oci.sh",
        publish_repository: "ghcr.io/proflyder/windows-node-bundle",
        publish_attest_glob: "windows-node*",
      },
    },
    {
      id: "logon-provider",
      platform: "native",
      title: "solutions/windows-logon-provider (Windows credential provider)",
      paths: [
        "solutions/windows-logon-provider/**",
        "platform/bazel/windows/**",
        "platform/bazel/zig/**",
        "MODULE.bazel",
      ],
      bazel: {
        roots: ["//solutions/windows-logon-provider"],
      },
      native: {
        workdir: "solutions/windows-logon-provider",
        kind: "script",
        test: "./run-tests.sh",
        build: "./build.sh",
        artifacts: [
          "out/HomeKompLogon.dll",
          "out/cp-selftest.exe",
        ],
        checksums: "out/SHA256SUMS",
        publish_script: "solutions/windows-logon-provider/publish-oci.sh",
        publish_repository: "ghcr.io/proflyder/windows-logon-provider",
        publish_attest_glob: "HomeKompLogon.dll",
      },
    },

    {
      id: "pulsar",
      platform: "native",
      title: "projects/station/pulsar (Rust station daemon, radio, installer)",
      paths: ["projects/station/pulsar/**"],
      bazel: {
        roots: ["//projects/station/pulsar"],
      },
      native: {
        kind: "pulsar",
        workdir: "projects/station/pulsar",
        publish_script: "projects/station/pulsar/publish-oci.sh",
        publish_repository: "ghcr.io/proflyder/pulsar-firmware",
        publish_attest_glob: "*",
      },
      rollback: {
        kind: "pulsar",
        source: "docs/OPERATIONS.md (Station and Pulsar, rollback to pulsar.prev)",
        instruction:
          "adb -s <station>:5555 shell 'cd /data/pulsar && cp -p pulsar.prev " +
          "pulsar.rollback && mv pulsar.rollback pulsar && /data/pulsar/ctl.sh reload'",
      },
    },

    {
      id: "repository",
      platform: "quality",
      title: "repository-wide gates",
      paths: [
        "platform/**",
        "docs/**",
        ".github/**",
        ".claude/**",
        "AGENTS.md",
        "CLAUDE.md",
        "requirements-test.txt",
        ".gitleaks.toml",
        "**/*.sh",
        "Cargo.toml",
        "Cargo.lock",
        "crate-universe.lock",
        "packages/rust/**",
        "projects/home/kubernetes/openbao/configure.py",
      ],
    },
  ],
};

export default config;
