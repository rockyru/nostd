# Specs and tasks (user guide)

Spec-driven work is optional. Tasks in **Direct** mode work as before;
nothing below changes Direct mode.

## Specs

A spec is a folder in a repository: `.nostd/specs/SPEC-NNN-<slug>/` with
`spec.md` and, optionally, `plan.md` and `tasks.md`. Create and edit specs
in **Agents → Specs**. Requirements (`REQ-001`) and acceptance criteria
(`AC-001`) are read from `spec.md`. The preview escapes HTML and opens only
http(s) links, in your browser.

Approving a spec or a plan records the exact `spec.md` / `plan.md` hash.
If the file changes later, the approval no longer counts.

## Workflow modes and gates

Pick a mode per task (**Agents → Tasks**). Starting a run checks the gates
of its mode:

| Mode | Stages | Gates before a run |
|---|---|---|
| Direct | implement, validate | none |
| Plan first | plan, implement, validate, review | plan linked; plan approved for the current files |
| Spec lean | specify, plan, tasks, implement, validate | spec linked; spec approved for the current files; plan approved |
| Spec full | all stages (specify, clarify, plan, tasks, analyze, implement, validate, review, converge) | as Spec lean, plus no blocking clarification questions |

An unmet gate blocks the run and says which gate failed. Commits from a
task-linked review also re-check the spec, the plan and the target branch.

## Spec Kit import

**Specs → Import from Spec Kit** reads an existing `.specify/` layout
read-only: it lists features, shows a preview (new, unchanged, changed,
hash conflicts) and imports into nostd's database only. It never writes
the repository. Imported specs are read-only in nostd. Re-import after you
change them in Spec Kit.

The optional actions (`specify init --here`, `integration upgrade`,
`integration status`) run only after a preview, a confirmation and a clean
`git status` of the paths they touch. nostd never installs Spec Kit and
never passes `--force`.

## Evidence

The **Evidence** tab of a spec shows coverage per requirement and
criterion. Evidence is added only by you:

- **Run** a validation command declared in the repository's config, after
  checking the exact command line shown.
- **Manual** evidence needs a note saying what you checked.
- **Waive** or mark **not applicable** with a reason. A waiver is not a pass.
- **Record CI result** (Ops → Pull requests, on a PR opened from an
  approved task review) reads that commit's GitHub Actions runs through
  `gh` and stores one `ci` row.

Evidence is tied to the Git tree it ran on and the spec revision. A file
or spec change makes it stale.

## Links in Ops

A PR opened with **Push & open PR** from an approved, task-linked review
shows a "Task TASK-0001 · SPEC-002" chip in Ops. The chip opens the task or
spec. The commit and any recorded CI runs are linked too.
