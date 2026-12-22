import numpy as np, onnxruntime as ort, time, platform
opts=ort.SessionOptions()
opts.intra_op_num_threads=4
opts.inter_op_num_threads=1
print(ort.__version__,platform.processor())
t=np.arange(512*1024+4096)/44100
pcm=np.stack([.2*np.sin(2*np.pi*220*t)+.25*np.sin(2*np.pi*440*t+b)+.3*np.sin(2*np.pi*88*t)*(t%0.5<.09) for b in (0,.3)])
s=np.fft.rfft(np.lib.stride_tricks.sliding_window_view(pcm,4096,axis=1)[:,::1024]*np.hanning(4096),axis=-1)
for f in ['scnet.int8.onnx','vocals.int8.onnx','vocals.fp16.onnx']:
    session=ort.InferenceSession(f,opts,providers=['CPUExecutionProvider'])
    x=np.stack([s.real,s.imag],axis=2).transpose(0,2,3,1).reshape(1,4,2049,-1)[:,:,:,:476] if f.startswith('scnet') else abs(s[:,:512,:1024])[:,None]
    inputs={session.get_inputs()[0].name:np.ascontiguousarray(x,dtype=np.float32)}
    times=[]
    for i in range(4):
        start=time.perf_counter()
        y=session.run(None,inputs)
        times.append(time.perf_counter()-start)
        assert all(np.isfinite(a).all() for a in y)
    print(f,[a.shape for a in y],times,flush=True)
    del session
