# my-video

A starter project for [rustmotion](https://github.com/krisnastwn/rustmotion).

```sh
cargo run --release -- studio                      # live preview with hot reload
cargo run --release -- render Hello out/hello.mp4  # render a video
cargo run --release -- render Hello out/hi.mp4 --prop name=Rust --prop color=#86efac
```

Requires [ffmpeg](https://ffmpeg.org) on your `PATH`.
