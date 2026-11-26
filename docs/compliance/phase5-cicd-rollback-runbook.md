# Phase 5 CI/CD & Rollback Runbook

## 1. Protected Environment & Production Approval Policy
1. **Non-production (`staging`, `preview`)**: Workflow dispatches and rollbacks may be triggered by the workspace operator without production sign-off, and are recorded in SQLite (`deployment_records`).
2. **Production (`production`)**:
   - Both `github_dispatch_workflow` and `cicd_record_rollback` enforce `approvedProduction: true` in both the Vue UI (`GitHubDashboard.vue`) and the Rust backend (`StorageService::record_deployment_action` and `commands::github_dispatch_workflow`).
   - Any attempt to deploy or roll back `production` with `approvedProduction: false` returns `403` (`GITHUB_ERROR`) and records nothing.
3. **Endpoint Allowlist**: `GhCliReadOnlyTransport::post_json` strictly allowlists only:
   - `/repos/{owner}/{repo}/actions/workflows/{workflow_id}/dispatches`
   - `/repos/{owner}/{repo}/actions/runs/{run_id}/rerun`
   - `/repos/{owner}/{repo}/actions/runs/{run_id}/rerun-failed-jobs`

## 2. Rollback Procedure
1. **Detect degradation**: Inspect linked server health metrics (`Servers & SSH` -> CPU, available memory, disk usage) or failed workflow job logs (`GitHub` -> `Actions Runs` -> `Jobs`).
2. **Select known-good ref**: Identify the last healthy git tag or commit SHA from `Deployment & Rollback Audit History`.
3. **Execute rollback**:
   - Open `GitHub` -> `CI/CD & Deploys` -> `Rollback Control`.
   - Choose target environment (`staging` or `production`), enter the known-good `git_ref`, and add a reason/runbook note.
   - For `production`, check **I explicitly approve this production rollback**.
   - Click **Record & Trigger Rollback** and re-dispatch the deploy workflow for that `git_ref` if automated re-provisioning is needed.
4. **Verify recovery**: Confirm workflow run succeeds and linked server health metrics stabilize.
