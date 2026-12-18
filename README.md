# github-cleaner

`ghc` shows what uses storage in your GitHub account and deletes old releases, container images, Actions caches and Actions artifacts.

## Why

GitHub keeps every release file, every container image and every Actions cache until somebody deletes it. A pipeline that publishes on each push adds more every day. One day GitHub mails you that your storage is 90% used.

The GitHub billing page shows one total. It does not show which repo holds the storage, and it offers no way to delete old items in bulk. Deleting by hand means hundreds of clicks, and one wrong click removes a version that a build still needs.

## Features

- `ghc scan` reads your whole account and shows the storage of each repo and each container image.
- `ghc clean` builds a cleanup plan from your rules, shows the plan, and deletes only what you select and confirm.
- `ghc` can delete four kinds of items: a release with its files, a container image version, an Actions cache and an Actions artifact.
- `ghc` holds no code that deletes a repo, a branch, a git tag or a commit. GitHub keeps the git tag of a deleted release.
- Guards protect the latest release, the newest items, and every version that your projects still pin.

GitHub cannot restore a deleted release, image version, cache or artifact. `ghc` therefore deletes nothing without a saved plan, a selection, and your account name typed in full.

## Requirements

- Linux or WSL
- A Rust toolchain with `cargo`
- The GitHub CLI `gh`, logged in to your account

## Install

Clone the repository and install the binary with `cargo`.

```sh
git clone https://github.com/alexandremahdhaoui/github-cleaner.git
cd github-cleaner
cargo install --locked --path app
```

`cargo install` builds `ghc` and copies it to `~/.cargo/bin/ghc`. Check the install:

```sh
ghc --version
```

`ghc` uses the login of `gh`. Add the two package scopes to that login:

```sh
gh auth refresh -h github.com -s read:packages,delete:packages
```

The scope `read:packages` lets `ghc` list container images. The scope `delete:packages` lets `ghc` delete an image version. `ghc` reads the token from `gh auth token` and keeps that token in memory only.

## Quick start

```sh
ghc scan
ghc clean --dry-run
ghc clean
```

1. `ghc scan` shows what fills your account. The scan only reads, and it needs no config.
2. Write your rules in `~/.config/github-cleaner/config.json`. The section Configuration shows the format.
3. `ghc clean --dry-run` prints the plan and deletes nothing.
4. `ghc clean` opens the plan. You select items, press `y` and type your account name.

## Usage

### Scan

```sh
ghc scan
```

A colored strip splits your storage by the five biggest places. A place is a repo or a container image. Below the strip, a list shows every place with its size.

| Key | Action |
|---|---|
| `↑` `↓` | move |
| Enter | open or close a place, then a kind, down to each release, image, cache and artifact |
| `q` | quit |

Container image versions share layers. `ghc` counts each layer once per image, so the size of an image is the storage that this image uses on GitHub.

With no terminal, for example in a pipe, `ghc scan` prints the same numbers as text.

### Clean

```sh
ghc clean
```

`ghc clean` runs a new scan, or offers the saved scan when that scan is under one hour old. `ghc clean` then saves the plan and shows it grouped by place. A kept item shows the guard that keeps it. No item is selected at the start.

| Key | Action |
|---|---|
| `↑` `↓` | move |
| Space | select or clear one item |
| `a` | select every item the plan offers |
| `n` | clear the selection |
| `y` | ask for your account name. Enter then starts the deletes |
| `q` | quit and delete nothing |

No key stops a run of deletes. Closing the terminal stops the run.

An Actions cache is a good first delete, because a pipeline rebuilds a cache.

### Options

| Command | Effect |
|---|---|
| `ghc clean --dry-run` | prints the plan and deletes nothing |
| `ghc clean --plan <file>` | loads a saved plan file and runs no scan |

`ghc clean` with no terminal refuses to delete, so a script can never delete with `ghc`.

## Configuration

`ghc` reads `~/.config/github-cleaner/config.json`. `ghc` has no default rule and no default age, so `ghc clean` offers nothing until this file exists.

```json
{
  "pin_files": ["/home/me/my-project/versions.yaml"],
  "rules": [
    { "kind": "release", "in": "my-repo", "max_age_days": 30, "keep_newest": 5 },
    { "kind": "image", "in": "my-image", "max_age_days": 30, "keep_newest": 5 },
    { "kind": "actions_cache", "in": "my-repo", "max_age_days": 7, "keep_newest": 1 },
    { "kind": "actions_artifact", "in": "my-repo", "max_age_days": 30, "keep_newest": 1 }
  ]
}
```

| Key | Meaning |
|---|---|
| `kind` | `release`, `image`, `actions_cache` or `actions_artifact` |
| `in` | a repo name, or the image name for the kind `image` |
| `max_age_days` | `ghc` offers only items older than this number of days |
| `keep_newest` | `ghc` always keeps this number of the newest items of that kind in that place |
| `pin_files` | absolute paths of text files that name versions you still use |

`ghc` never deletes a release or an image whose tag appears as a whole word in a pin file. A pin file can have any format. A workspace file that pins `v1.4.2` protects the release `v1.4.2` and the image `v1.4.2`.

`ghc` stops with a named error on an unknown key, on a `max_age_days` of 0, on a `keep_newest` of 0, on two rules for the same kind and place, and on a pin file it cannot read.

## Guards

The guard checks every item when `ghc` builds the plan. Right before the deletes of a place, `ghc` lists that place again on GitHub and the guard checks every item a second time.

| Guard | What the guard keeps |
|---|---|
| `no-rule` | every item of a place that no rule of the config names |
| `too-young` | an item younger than `max_age_days` |
| `newest-kept` | the newest `keep_newest` items of a kind in a place |
| `pinned` | a release or an image whose tag appears in a pin file |
| `latest` | the release that GitHub marks as latest, and an image with the tag `latest` |
| `part-of-kept-image` | a platform part that a kept image points at |
| `part-without-parent` | an image version with no tag that no image points at |
| `changed-since-plan` | an item whose name, size, creation time, tags, parts, layers or latest mark changed on GitHub after the plan |
| `not-selected` | an item you did not select |
| `wrong-account` | every item of a plan made for another account than the login |
| `facts-unavailable` | an item that `ghc` cannot read again |

An image for two platforms is one version with a tag plus one version with no tag per platform. `ghc` calls a version with no tag a part. `ghc` deletes a part only together with every image that points at that part. `ghc` deletes the parts of an image before the image.

## Files

| Path | Content |
|---|---|
| `~/.config/github-cleaner/config.json` | your rules and pin files |
| `~/.local/state/github-cleaner/scans/` | one file per scan |
| `~/.local/state/github-cleaner/plans/` | one file per plan |
| `~/.local/state/github-cleaner/deleted.jsonl` | one line per delete, with the full record of the deleted item |

## Rate limit

GitHub allows 5,000 API requests per hour for one account. A scan costs three requests per repo, so an account with 100 repos pays about 300 requests per scan. That allows about 16 scans per hour.

`ghc` reads the request limit before it scans. When the limit cannot cover a scan, `ghc` stops and says in how many minutes to run again. `ghc clean` reuses a saved scan for one hour, and that reuse costs no request.

## Development

`ghc` is two Rust crates. `core` holds the types, the ports and the controllers, and it does no I/O. `app` holds the adapters, the terminal views and the binary.

```sh
forge build ghc
forge test-all
```

## License

Apache 2.0
