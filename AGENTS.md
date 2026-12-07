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

## CI budget and run discipline

The CI budget is intentionally strict. A normal work session must create **one CI workflow run by default and no more than two workflow runs in total**. For this repository, the expected upper bound for a source-changing push is the existing pair: `Verify` and, only when its source scope is affected, `Verify Export Engine`.

1. **Inspect before triggering.** Before pushing, inspect the exact target SHA and its existing Actions runs/checks. Reuse valid results for the same SHA; never dispatch or rerun a workflow just to obtain another visible run.
2. **One final push, one automatic CI wave.** Batch related implementation, tests, workflow edits, and documentation into the single delivery commit described above. Push once and let the existing push triggers start the required checks. Do not push intermediate commits to watch CI repeatedly.
3. **Hard session cap.** Do not intentionally start a third workflow run in one work session. A second run is allowed only when it is a distinct, relevant verification suite that the first run does not cover (for example, the export-engine suite). If a workflow already covers the changed code and its dependencies, do not launch another overlapping workflow.
4. **No duplicate manual dispatch.** Do not use `workflow_dispatch`, the GitHub Actions UI, or an API dispatch when a push-triggered run already exists for the same SHA and purpose. Manual dispatch is reserved for a documented case where the required workflow was not triggered and no equivalent successful run exists.
5. **Retry narrowly.** If a run fails, inspect its job and step logs and identify the root cause first. Prefer rerunning only failed jobs when the failure is transient and the workflow supports it. Do not rerun successful jobs, clone a run, or launch a whole second/third copy to hide a queue delay.
6. **Queued is not failed.** A `queued` or `pending` run is not evidence of a test failure. Inspect whether a runner job was actually created. Do not create more runs to "unstick" a queued run; diagnose runner assignment, concurrency, and queue state first. If the exact-SHA run is already active or pending, wait for or investigate that run rather than dispatching a duplicate.
7. **Keep concurrency bounded.** Preserve workflow-level concurrency groups that serialize the same workflow/ref. Do not add `queue: max` or broaden concurrency groups without measured need; a large backlog is not a substitute for controlled validation. Do not change cancellation behavior casually: cancelling an active run can destroy useful test evidence, while retaining every obsolete pending run can create waste.
8. **Do not game required checks.** Never add `[skip ci]`, `[ci skip]`, or equivalent commit-message markers merely to save a run. GitHub documents that skipped path/branch/commit-message workflows can leave required checks pending and block merging. Use path filters only when the dependency scope is understood and required checks remain satisfiable.
9. **Avoid workflow overlap.** Before adding a workflow or widening its trigger paths, compare it with existing workflow triggers and test commands. Prefer adding a relevant job to an existing workflow or making job-level change detection explicit over creating a third workflow that repeats the same compilation/tests.
10. **Document exceptions.** If more than two runs are genuinely unavoidable (for example, a release candidate plus a security-critical independent verification), stop and document the reason, the distinct evidence each run provides, and why the existing run cannot be reused. Never exceed the cap merely for convenience.

The cap is a run budget, not permission to omit required quality gates. Select the smallest complete set of checks that covers every changed component and its transitive dependencies, and report any validation that remains unverified.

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
