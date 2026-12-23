# ws-transcode

Converts one video for the hub and ends. [Decision record 0008](../../docs/decisions/0008-transcoding-service.md) says why it exists and how it is confined; [`ws-transcode-http`](../../crates/ws-transcode-http/README.md) says what goes over the connection. [`deploy/ffmpeg.sh`](../../deploy/ffmpeg.sh) builds its ffmpeg. `ws-transcode.socket` in [`deploy/files`](../../deploy/files) starts it on a server of its own, which nobody has rented yet.

```sh
ws-transcode /path/to/ffmpeg
```

Standard input and output are the connection to the hub. It reads no setting and no variable. Its exit code is 1 after a `503`, 2 without the path of ffmpeg, and otherwise 0, also when it gave the job up or the hub was gone.

## A job

1. It looks whether another job or a network is in reach. If so, it answers `503` without a look at the request.
2. It reads the head and the line of the job. If something in them that the hub decides is not what it was made for, it answers `400`. Both count as no try at the hub, which has sent no byte of the video yet.
3. It answers `200` and writes the original to a file. From here on the hub hears every 10 seconds that the job goes on.
4. ffmpeg decodes the original once and writes all renditions.
5. Each becomes a clean copy (`ws_video::clean_copy`), which goes to the hub.

| Given up with | When |
|---|---|
| unreadable | ffmpeg ended with an error or crashed |
| unclean | what ffmpeg wrote is no video `ws-video` accepts |
| over a limit | a size is asked for that it does not make; the job took 102 minutes, which is when the hub gives up the longest video; a file grew over 1 GiB; the disk was full; ffmpeg was killed, as the kernel does without memory |
| fault | anything else, such as an ffmpeg that is not there |

When the hub closes the connection, the job ends within 20 seconds. When the hub goes without a word, as a server without power does, the program learns it from its writes, after about 15 minutes. The 102 minutes count from the `200` to the last clean copy: a job that waits for its request, or for a hub that does not read, ends with the two hours of the unit.

A job given up while the original still arrives leaves bytes unread, and the kernel then resets the connection. The hub may see a break instead of the reason. Either is a try.

## What holds

- **No name.** The original and the renditions are files without a name (`O_TMPFILE`), gone when the program ends, however it ends. ffmpeg gets them as open descriptors, and `fd` is the only protocol it may use.
- **No choice for a stranger.** The arguments of ffmpeg are fixed but for numbers from the hub, each checked before. One demuxer and one decoder are named.
- **No word in a log.** What ffmpeg says goes nowhere. The program writes one line to standard error when a job fails, out of a closed set.
- **No process left.** ffmpeg runs in a process group of its own, which the program kills at the end of every job. A process that leaves the group ends with the program, which is process 1 of its namespace.

## What the unit gives

`deploy/files/ws-transcode@.service`. The program needs these from it:

- `StandardInput=socket`, `StandardOutput=socket`, `StandardError=journal`.
- **The wall between jobs:** `PrivatePIDs=yes`, which systemd has from version 257 on. All jobs have the same user, also with `DynamicUser=yes`, and a process may open the files of another one of its user through `/proc`, those without a name too. A taken-over ffmpeg could else give one person's video the pictures of another. The program refuses to work unless it is process 1.
- `InaccessiblePaths=/dev/shm`, which jobs side by side would share.
- `KillSignal=SIGKILL`: process 1 does not hear a `TERM`.
- **Both walls against the network:** `PrivateNetwork=yes` and `RestrictAddressFamilies=none`. The program refuses to work unless both stand. A kernel with the modules for tunnels gives each new namespace `tunl0`, `sit0` or `ip6tnl0`, and then every job gets `503`: `setup.sh` sets `net.core.fb_tunnels_only_for_init_net=1` against that. `io_uring` opens sockets past the second one, so the call filter takes `@aio` away from `@system-service`.
- `PrivateTmp=yes`, with `/var/tmp` on a disk with room for the original and twice its renditions.
- `LimitCORE=1`, against dumps of ffmpeg's memory. At 0, the kernel still starts a program that takes dumps, where one is set.
- `MemoryMax=1G` with `OOMPolicy=continue`, so that the hub hears the reason when ffmpeg is killed. `LimitFSIZE=1G`, two hours at most, and the default `KillMode`, which ends what left the process group.

## Its ffmpeg

`deploy/ffmpeg.sh` pins ffmpeg, x264 and their assembler by checksum, and builds a program with nothing else in it. `release.sh` packs it, with its licence, and puts its sources beside the release. After a change here or there, convert two videos with it, as the CI job `release` does:

```sh
deploy/ffmpeg.sh build target/ffmpeg
WS_FFMPEG=$PWD/target/ffmpeg/ffmpeg cargo test --locked -p ws-transcode --test job -- --ignored
```

It has to be a version whose `scale` has the option `reset_sar`. It needs the protocol `fd`, the demuxer `mov`, the decoder `h264`, the encoder `libx264`, the muxer `mp4`, and the filters `setpts`, `fps` and `scale`. For a turned video ffmpeg adds `transpose`, or `hflip` and `vflip`, by itself, so these belong to the build too. ffmpeg's own program brings a few more filters along, such as `crop` and `rotate`, which no argument names.

**New versions.** ffmpeg gets fixes for hostile files several times a year. The workflow `ffmpeg.yml` looks each week and fails once a newer ffmpeg, or a newer commit on the branch `stable` of x264, is out. Then follow the comment at the pins in `deploy/ffmpeg.sh`, and give the servers a new release.

## Decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How ffmpeg gets the files | Descriptors of files without a name | Fixed paths: a kill would leave the files behind, and ffmpeg would need the protocol `file`, which opens others too |
| Something the hub decides and it was not made for | `400`, no try | Giving the job up: a hub that is newer by a rendition would lose three tries for every video |
| A size or a time that follows from the file | A try: it gives up a size it does not make, and leaves a time to ffmpeg and the hub's checks | `400`: a stranger could make a video that comes back every 30 seconds for ever |
| The wall between jobs | A namespace of processes for each | `MaxConnections=1`: the second core would idle, and a video wait behind each long one. A user for each place: systemd cannot give a connection one of a set |
| The level of H.264 | x264 states the lowest that fits | `-level 3.1`, which it writes even where the pictures are over it. The hub would then not see it |
| Threads instead of tokio | One that reads, one that watches | tokio reads files and standard input on threads too, so it would add a runtime for one connection and save nothing |
| Where ffmpeg comes from | Our own build, from the newest release | Ubuntu's package: hundreds of decoders, and security fixes only with Ubuntu Pro. A ready-made binary: nobody here could say what is in it |
| When the weekly job fails | At any newer release of ffmpeg | At a fix for the branch we ship alone: no list says which fix of a branch is its last |
| The assembler | Built from its pinned source | That of the machine: every build machine would need one, and each would make another program |
| The limit on a file | 1 GiB for each, as for an original | What its rate allows: the hub checks that, and it stops no ffmpeg that was taken over, which can write many files |
