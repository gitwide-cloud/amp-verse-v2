# Phase H CPU benchmark

Windows x64, AMD family 25 model 68, ONNX Runtime 1.22.1 CPU provider, four intra-op threads, one inter-op thread. Run tools/bench-stems.py alongside the verified model files with NumPy 2.2.6. Synthetic stereo tones and pulses at 44.1 kHz. Times in seconds exclude model loading, Fourier transforms and file I/O. Each row shows one warm-up followed by three measured runs.

| Model | Input frames | Warm-up | Three runs | Median |
| --- | ---: | ---: | --- | ---: |
| SCNet INT8 | 476 | 1.930 | 1.769, 1.677, 1.693 | 1.693 |
| Spleeter vocals INT8 | 512 | 0.176 | 0.093, 0.083, 0.083 | 0.083 |
| Spleeter vocals FP16 | 512 | 0.085 | 0.073, 0.070, 0.070 | 0.070 |

The two Spleeter variants differ in precision. SCNet predicts all four sources. Spleeter FP16 is the fastest candidate for two-part playback. The benchmark checks finite outputs only. Listening quality and laptop and Pixel performance remain unmeasured.

Sources and SHA-256 values

- https://huggingface.co/square-zero-labs/scnet/tree/af9bf78fdf676109a67211b32a3b54a1069acd40 scnet.int8.onnx 98228931494151762a1c4ab1ec7899a894b1f81fd4a509921a9d2f9bacc50845
- https://huggingface.co/csukuangfj/sherpa-onnx-spleeter-2stems-int8 vocals.int8.onnx 6e9721864c0c1a6d86eaae92de71637b2daeb3df769c9c536053b46be8dd10aa
- https://huggingface.co/csukuangfj/sherpa-onnx-spleeter-2stems-fp16 vocals.fp16.onnx 24cef84aedcd1fe87c0b743ef3370ad34dc1fabf6c9014d6128a75a538c7b668

## Local Windows x64 staging

From the repository root, with the verified benchmark inputs and an existing folder containing the desktop or server executable, run

```powershell
./tools/package-stems.ps1 -SourceDir ../Build/stem-bench -DestinationDir ../Build/target/release
```

The script verifies SHA-256 before and after copying and refuses to overwrite mismatched files. It places the vocals model and ONNX Runtime 1.22.1 CPU DLL in the executable’s adjacent `stems` folder, with the runtime license, third-party notices and privacy statement. Windows checks the runtime and model before inference. The supported DLL SHA-256 is `c7151fd9844ad7c7d18525f1177e9ef62d91e4a6ac3583d0be700554a2b2b1d6`.

`AMP_STEMS_MODEL` and `ORT_DYLIB_PATH` independently override the fallback locations. Keep the runtime path absolute. An invalid override fails verification. Other platforms still require explicit paths.

Keep the staged folder local. The [model listing](https://huggingface.co/csukuangfj/sherpa-onnx-spleeter-2stems-fp16) does not establish redistribution rights for this converted file. The public installer and release workflow must omit the model until those rights are confirmed.

## Lab four-part CPU worker

The separate opt-in Lab worker uses the [SCNet INT8 ONNX conversion](https://huggingface.co/square-zero-labs/scnet) at revision af9bf78fdf676109a67211b32a3b54a1069acd40. The [author confirms MIT coverage of trained weights and conversions](https://github.com/starrytong/SCNet/issues/35). The package checks the model and MIT notice against tools/narrator/assets.json and includes LICENSES/narration/SCNet.txt. This does not change the licensing decision for Spleeter above.

On Windows x64, the native Release worker and ONNX Runtime 1.22.1 CPU (4 threads) processed an 11-second stereo 48 kHz synthetic tone and pulse fixture in 7.41 s including Python generation, model load and reconstruction checks. The packaged check requires four non-silent sources and reconstruction error below -60 dB relative to input. This checks signal integrity only. It does not measure perceptual separation quality. No music collection was accessed.
