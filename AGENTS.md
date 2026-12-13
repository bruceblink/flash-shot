# Development workflow

- Complete one bounded feature at a time.
- Run validation proportional to the feature risk before committing.
- Commit each completed feature separately.
- Do not commit incomplete work or work whose validation fails.
- Unless the user explicitly selects another branch, develop directly on `main`; do not recreate or route work through `dev`.

- For formal releases, follow docs/release-policy.md. Do not create a version tag until the exact version-preparation commit on main has passed CI; verify the uploaded draft and published release assets and the approved signature mode.
