# Docker

The Rust port in the same container as upstream's [targets/docker](../../targets/docker):
one static musl `olaf` in an image without a shell, running as user 65532,
with the index in the `/data` volume and music mounted read-only at `/music`.

From the repository root (with the FFmpeg submodule checked out):

```bash
docker compose -f rust/docker/compose.yml build
OLAF_MUSIC_DIR=/absolute/path/to/music docker compose -f rust/docker/compose.yml run --rm olaf store song.mp3
docker compose -f rust/docker/compose.yml run --rm olaf query song.mp3
```

or with plain Docker:

```bash
docker build -f rust/docker/Dockerfile -t olaf-rs .
docker run --rm -v olaf-data:/data -v "$PWD:/music:ro" olaf-rs query song.mp3
docker run --rm -i -v olaf-data:/data olaf-rs query - < song.mp3
```

`olaf rest serve --listen 0.0.0.0:8080` with `-p 8080:8080` serves the REST API
from a container.

## Check

`rust/bench/docker_check.sh olaf-rs` compares an image with upstream's: its
settings, every file with its mode and owner, and what a series of containers
sharing one volume print (store, stats, queries from a mount and from stdin,
has, delete, an error, the REST server on a published port, and that there is
no shell). The expected session, `rust/docker-cases/session.txt`, was recorded
from upstream's image with `--record`. CI runs the check on amd64 and arm64.
