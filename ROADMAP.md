# Roadmap

## Waits never drop, and the page tells the truth {#reliable}

Joakim can leave sessions running and trust two things. A question or message gets through once, even when the daemon stalls or restarts. A card that says "working" really is working. When a session dies or a resume fails, the card says why.

## Infra changes only through approved errands {#infra-approved}

A session's ssh can look at a host but not change it. Deploys and auth run only as `ludwig run` errands that Joakim approved, with keys that sessions never hold. Joakim decides which keys and users.

## Sandboxed sessions get through their normal day {#sandbox-flow}

A session in the sandbox does its usual git, hooks and CI work without hanging or failing silently. Git that reaches a remote fails at once. Stale hooks show on the card with the one command Joakim runs. A repo reads its own CI with a read-only token.

## Disk and memory in sight {#budget}

The page shows free disk and what each repo's checkout, worktrees and `target/` take, and warns under a threshold, so the coordinator can ask the biggest repo to clean up before Nix builds fail. Idle environments' memory comes after, once it hurts.

## One repo watches every environment {#devops}

A devops repo, brainstormed with Joakim first: it watches the environments Ludwig knows (presemble's boxes, MDMA's Pis) and owns other repos' deploys, without running unreviewed code from their sessions.

