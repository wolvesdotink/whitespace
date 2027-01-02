# ws-transcode-http

What the hub and the service that converts videos say to each other, and the hub's side of it. [Decision record 0008](../../docs/decisions/0008-transcoding-service.md), section 3, says why it is so. [The media module](../modules/media/README.md) calls it; the service (step 4) uses the same types.

## One connection is one job

1. The hub sends `POST /jobs` over HTTP/1.1, with a `content-length`. The body is one line of JSON of at most 64 KiB, then the original:

   ```json
   {"size":7500000,"renditions":[{"width":1280,"height":720,"crf":24,"max_bps":3750000}],"cuts":[6000000]}
   ```

   `crf` is the quality that x264 holds, and `max_bps` the rate above which it gives way. `cuts` are microseconds from the first picture the file holds, also where its edit list starts later: ffmpeg does that with `-ignore_editlist 1` and `setpts=PTS-STARTPTS`. The line names no account, post or content id.
2. The service answers `200` once it has read the line. **Only then does the hub send the original.** A server with no place left closes the connection, and no byte of the video has left the hub.
3. The answer is a row of frames until the connection ends. A frame is a head of 6 bytes, and after that of a rendition its MP4:

   | Byte 0, the kind | Byte 1 | Bytes 2 to 5, the highest first |
   |---|---|---|
   | 0, still working: every 10 seconds, from the `200` on | 0 | 0 |
   | 1, a rendition | its place in the line, from 0 | the bytes of the MP4 that follows |
   | 2, given up | 1 the original cannot be read, 2 the result is no clean copy, 3 over a limit, 4 another fault | 0 |
   | 3, done | 0 | 0 |

`Job::from_line` and `Frame::head` are the service's half. `from_line` checks the form alone: the service bounds the line and checks each value. It reads the video and sends frames at the same time.

## The hub's side

`Transcoders::new` takes the addresses, each `http://host:port` and nothing more. It reads no setting itself. `convert` gives the job to the first server that takes it and returns one file for each rendition, in the order asked for. **Nothing has looked into these files**: `ws_video::repackage_with` does.

| `Failure` | When | A try? |
|---|---|---|
| `NoServer` | Each server refused the connection, closed it, or gave another answer than `200`, or none within 10 seconds | No |
| `Failed` | After the `200`: no byte for 30 seconds, longer than 2 minutes and ten times the video, broken off, given up, or an answer that is not exactly the renditions asked for | Yes |
| `Own` | The original could not be read or was shorter than said, or a file was not written | No |

A rendition may have the bytes that its highest rate gives in the length of the video and at least two seconds more, and 4 MiB for its boxes. A head that says more ends the job before a byte of it is written. No word of an answer reaches an error: they carry fixed texts and the number of a status.

`convert` spawns a task for the connection, so it needs a tokio runtime, and writes to the files on the task that polls it. Whoever drops its future closes the connection, and with it the job on the server. When `convert` ends, however it ends, it holds neither the connection nor the original.

## Decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| When the video leaves the hub | After the `200` | At once, as HTTP allows: a busy server would get the first megabytes for nothing, and the hub would have to read the original again for the next one |
| Another status than `200` | The server did not take the job, so it is no try | A try: while hub and service have different versions, every new video would lose its three tries |
| A field the service does not know | It refuses the line | Passing over it: the service would make something else than was asked |
| How the answer is built | Frames of our own in the body | `multipart`, a parser for text on bytes we do not trust; a connection for each rendition, which would decode the video again for each |
| Silence | No byte for 30 seconds | No whole frame for 30 seconds: a large rendition over a slow line would end a good job. The limit of the whole job ends one that drips |
| The address | `http` with a host and a port. **Videos cross the private network unencrypted**; the firewall of the converting server takes port 8090 from the hub's private address alone (0008, sections 3 and 4). A host that ends in a number has to be a plain IPv4 address, since a resolver reads `010.0.0.5` as the public 8.0.0.5 | `https`, which the service does not speak; and a port of our own when none is named, which would hide where the videos go |
| The limits in time | Constants of the crate | Settings: nobody has a reason to change them yet |
