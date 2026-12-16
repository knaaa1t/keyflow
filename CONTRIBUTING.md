# Contributing

Thanks for your interest in Keyflow. The project is an early-stage Windows application, so please open an issue first for large changes or new features.

## Before submitting

1. Create a branch for your change.
2. Keep changes focused and follow existing Rust formatting.
3. Do not commit `config/config.toml`, personal `.lnk` shortcuts, credentials, or other machine-specific files.
4. Run the checks from the project root:

   ```powershell
   cargo fmt --all -- --check
   cargo test
   cargo check
   ```

5. In your pull request, explain the behavior change and list the checks you ran.

Windows-specific integration should be tested on Windows. Do not test input automation against an application or window that you do not control.
