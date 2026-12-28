## Summary

<!-- What changed and why? -->

## Related issues

<!-- Use "Closes #123" if this resolves an issue. Otherwise, feel free to remove this section. -->

## Testing

<!-- What did you check, on which platform, and what were the results?
     Mention any checks you couldn't run. Redacted CLI output or a dashboard screenshot can help.
     For docs only, describe the links, examples or formatting you checked. -->

## Checklist

<!-- For code changes, check the items that passed on your platform.
     Remove items that don't apply. For docs only, you can omit this checklist. -->

- [ ] `cargo fmt --all -- --check`
- [ ] `cargo clippy --all-targets -- -D warnings`
- [ ] `cargo clippy --lib --bins -- -D warnings -D clippy::unwrap_used -D clippy::expect_used`
- [ ] `cargo test`
- [ ] Added or updated tests where needed.
- [ ] Updated the documentation for user-visible changes.

<!-- If AI contributed substantially, briefly mention how you used it.
     Review and verify the changes yourself. Keep prompts and agent conversations private. -->
