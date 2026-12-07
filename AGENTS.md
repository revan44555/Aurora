# Repository instructions

These instructions apply to the entire repository unless a more specific `AGENTS.md` overrides them.

## Work directly on main

- Use the existing `main` branch for repository work.
- Do not create feature branches, temporary branches, worktrees, or pull requests unless the repository owner explicitly asks for them.
- Before editing, read the current `main` HEAD and inspect the relevant source, tests, workflows, and existing research notes.
- Never overwrite or discard unrelated changes. If the target branch has moved since inspection, refresh the base and re-check the planned changes before publishing.

## Batch changes; one commit and one push

The default unit of delivery is one complete, user-requested work batch—not one file, bug, or individual fix.

1. Inspect the full scope and list the related fixes, tests, documentation, and workflow changes before editing.
2. Implement all in-scope changes together. Do not create intermediate commits or push after each fix.
3. Add or update regression tests and documentation in the same batch as the implementation.
4. Run the relevant local checks after all changes are assembled. Do not publish a knowingly incomplete or failing batch.
5. Review the complete diff as one change set. Check for unrelated edits, generated files, secrets, accidental API changes, missing tests, and consistency between code and documentation.
6. When the entire batch is ready, create exactly one descriptive commit containing all in-scope changes.
7. Push that commit to `main` exactly once. Do not split the batch into multiple commits or pushes for convenience.

A post-push CI failure is an exception only when the failure could not reasonably be detected before publishing (for example, a hosted-runner or environment-specific failure). In that case, diagnose the actual cause, assemble all necessary corrections and regression coverage into one corrective batch, validate it, and make one consolidated follow-up commit/push. Never push speculative or one-line-at-a-time fixes.

## Validation and evidence

- Select checks based on the changed components: Rust tests, Kotlin/Gradle unit tests and compilation, shell/YAML validation, native build checks, and relevant workflow checks.
- Run the narrow regression tests for each changed behavior, then the broader feasible suite.
- Record the exact commit SHA and the exact checks that passed or failed.
- Distinguish local test results, hosted CI results, and physical-device/benchmark results. Never describe a queued, cancelled, skipped, or unavailable check as successful.
- Do not claim device performance improvements without repeatable before/after measurements on identified hardware and matching test conditions.
- If a required check cannot be run, state the limitation and its impact before publishing; do not fabricate evidence.
- After the single push, inspect the workflow runs for that exact SHA. If a run fails, follow the consolidated corrective-batch rule above.

## Change quality

- Prefer the smallest complete fix that addresses the demonstrated root cause.
- Preserve existing behavior and compatibility outside the intended change.
- Add regression coverage for each fixed defect where practical.
- Do not suppress errors, weaken tests, or change thresholds merely to make CI green.
- Keep performance claims evidence-based; theoretical bandwidth or allocation calculations are not measured speedups.
- Update research/audit notes when findings, implementation status, or validation evidence change. Mark work as complete only when its stated acceptance criteria are met.

## Delivery report

At the end of a work batch, report:
- the root causes found and the changes made;
- the single commit SHA and confirmation that it was pushed to `main`;
- checks run and their exact outcomes;
- remaining risks, unverified scenarios, and work intentionally left open.

Do not report the batch as fully complete while material validation remains pending.
