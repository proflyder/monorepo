# SRV4. mcp-gateway and shared chat

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

Base: `db64ffd4`. `gw/` below means `solutions/mcp-gateway/crates/mcp-gateway/src/`.

## SRV4-02. The in-process push path of home-chat has no production user

- P3, dead-code, size S
- Where: `packages/rust/home-chat/src/turn.rs` (`ChatPush`), `packages/rust/home-chat/src/lib.rs` (`Options::push`, `push_message`), `solutions/agent-host/crates/agent-host/src/conversations.rs` (`start`)
- Problem: agent-host passes `push: None`, and the gateway relay sends every push.
- Fix: delete the field and the trait together with the argument in agent-host. S.
- Left open: the gateway adapter is deleted. The rest needs the same change in agent-host, which sets the field.
