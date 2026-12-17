# Contributing

This project is not accepting contributions at this time.

Feature requests and RFEs are welcome as issues, with `[FEATURE]` or `[RFE]`
in the title. Bug reports are welcome too: say which GPU, driver, graphics API
and operating system they happened on.

Building and running are described in the [README](README.md).

Developers: notes on the internal test scenes (debug builds only, not shipped)
are in [`docs/internal/`](docs/internal/).

## Branches

- `develop` is where work goes on: every change lands there first, and
  what is open is listed in [`docs/remaining-work.md`](docs/remaining-work.md)
  and the near-term section of [`docs/roadmap.md`](docs/roadmap.md).
- `main` is the last state that passed its checks. `develop` is merged into
  it only when the workspace's tests pass, the demo opens every installed pack,
  and anything that touches rendering or GPU memory has been through the
  test machines' round on every backend they have.
- A release is a tag on `main`.
