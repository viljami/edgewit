# Edgewit's additions to the studio roles

`studio` (agent-studio's conductor) adds `<role>.md` from this folder, as it is on `main`, to that role's prompt as project rules. These files hold only what is specific to Edgewit. The generic process (rounds, give-up reasons, the conductor block, commit trailers, splitting, "leave it better") lives in agent-studio and is not repeated here.

Human-owned, like `.claude/`. `.claude/agents/*.md` are the full agents for running a role by hand with `claude --agent`; when you change a rule here, change it there too.
