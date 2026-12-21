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
