// One fixed 11-second stereo float block in, four stereo PCM16 pairs per
// frame out (vocals, drums, bass, melody). No paths or executable arguments.
#define ORT_API_MANUAL_INIT
#include <onnxruntime_cxx_api.h>
#include <algorithm>
#include <array>
#include <cmath>
#include <complex>
#include <iostream>
#include <stdexcept>
#include <cstdint>
#include <vector>
#ifdef _WIN32
#include <fcntl.h>
#include <io.h>
#include <windows.h>
#else
#include <dlfcn.h>
#endif

namespace {
void check(bool ok) {
    if (!ok) throw std::runtime_error("invalid separation data");
}
void runtime() {
#ifdef _WIN32
    _setmode(_fileno(stdin), _O_BINARY);
    _setmode(_fileno(stdout), _O_BINARY);
    auto lib = LoadLibraryW(L".\\onnxruntime.dll");
    check(lib != nullptr);
    auto init = reinterpret_cast<decltype(&OrtGetApiBase)>(GetProcAddress(lib, "OrtGetApiBase"));
#else
    auto lib = dlopen("./libonnxruntime.so", RTLD_NOW | RTLD_LOCAL);
    check(lib != nullptr);
    auto init = reinterpret_cast<decltype(&OrtGetApiBase)>(dlsym(lib, "OrtGetApiBase"));
#endif
    check(init != nullptr);
    auto api = init()->GetApi(ORT_API_VERSION);
    check(api != nullptr);
    Ort::InitApi(api);
}

constexpr int frames = 48000 * 11, length = 44100 * 11;
constexpr int n = 4096, hop = 1024, bins = n/2+1, steps = 476;
constexpr double pi = 3.14159265358979323846;
using C = std::complex<float>;
using Spectrum = std::array<C,n>;

// Unitary radix-2 transform. SCNet was trained with rectangular windows.
void fft(Spectrum& s, bool inverse) {
    static const auto roots = []{
        std::array<C,n/2> r{};
        for (int k=0;k<n/2;++k) r[k]=std::polar(1.f, float(-2*pi*k/n));
        return r;
    }();
    for (int i=1,j=0;i<n;++i) {
        int bit=n/2;
        for (; j&bit; bit>>=1) j^=bit;
        j^=bit;
        if (i<j) std::swap(s[i],s[j]);
    }
    for (int size=2;size<=n;size*=2) {
        for (int off=0;off<n;off+=size) for (int j=0;j<size/2;++j) {
            auto w=roots[j*(n/size)];
            const C b=s[off+j+size/2]*(inverse ? std::conj(w) : w);
            s[off+j+size/2]=s[off+j]-b;
            s[off+j]+=b;
        }
    }
    for (auto& x:s) x/=64.f;
}

// Exact rational phase cycles between 48 kHz and 44.1 kHz. Low-pass before
// downsampling. Reuse the small bank for every channel and every window.
template<int In, int Out>
float convert(const float* src, int stride, int samples, int i) {
    static const auto bank=[]{
        std::array<std::array<float,32>,Out> weights{};
        for (int p=0;p<Out;p++) {
            double total=0;
            for (int k=0;k<32;k++) {
                double t=k-15-double(p)/Out;
                double x=t*pi*std::min(1.,double(Out)/In);
                double w=(x==0 ? 1. : std::sin(x)/x)*(1+std::cos(t*pi/16));
                weights[p][k]=float(w);
                total+=w;
            }
            for (float& w:weights[p]) w/=float(total);
        }
        return weights;
    }();
    const auto& w=bank[i*In%Out];
    int base=i*In/Out-15;
    float y=0;
    for (int k=0;k<32;k++) y+=src[std::clamp(base+k,0,samples-1)*stride]*w[k];
    return y;
}
constexpr size_t index(int plane, int bin, int t) {
    return (plane*bins+bin)*steps+t;
}

void separate(Ort::Session& model, const std::vector<float>& pcm) {
    double mean=0, variance=0;
    for (int i=0;i<frames;i++) {
        float v=(pcm[i*2]+pcm[i*2+1])*0.5f;
        check(std::isfinite(v));
        mean+=v;
        variance+=v*v;
    }
    mean/=frames;
    const float scale=float(std::sqrt(std::max(1e-8,variance/frames-mean*mean)));
    std::vector<float> tensor(4*bins*steps), audio(length);
    Spectrum s{};
    for (int ch=0;ch<2;ch++) {
        for (int i=0;i<length;i++) audio[i]=(convert<160,147>(pcm.data()+ch,2,frames,i)-float(mean))/scale;
        for (int t=0;t<steps;t++) {
            for (int k=0;k<n;k++) {
                int i=std::abs(t*hop+k-n/2);
                // Pad the 11 s block to 475 hops before centered reflection.
                if (i>=475*hop) i=2*475*hop-2-i;
                s[k]=i<length ? audio[i] : 0.f;
            }
            fft(s,false);
            for (int f=0;f<bins;f++) {
                tensor[index(ch*2,f,t)]=s[f].real();
                tensor[index(ch*2+1,f,t)]=s[f].imag();
            }
        }
    }
    const int64_t shape[]={1,4,bins,steps};
    auto cpu=Ort::MemoryInfo::CreateCpu(OrtArenaAllocator,OrtMemTypeDefault);
    auto input=Ort::Value::CreateTensor<float>(cpu,tensor.data(),tensor.size(),shape,4);
    const char* inputs[]={"mix_spec"};
    const char* outputs[]={"stems_spec"};
    auto result=model.Run(Ort::RunOptions{nullptr},inputs,&input,1,outputs,1);
    check(result[0].GetTensorTypeAndShapeInfo().GetShape()==std::vector<int64_t>({1,16,bins,steps}));
    auto* out=result[0].GetTensorData<float>();
    std::vector<float> separated(frames*8);
    constexpr int order[]={3,0,1,2};
    for (int part=0;part<4;part++) for (int ch=0;ch<2;ch++) {
        const int plane=order[part]*4+ch*2;
        std::fill(audio.begin(),audio.end(),0.f);
        for (int t=0;t<steps;t++) {
            for (int f=0;f<bins;f++) {
                s[f]={out[index(plane,f,t)],out[index(plane+1,f,t)]};
                if (f>0 && f<n/2) s[n-f]=std::conj(s[f]);
            }
            fft(s,true);
            for (int k=0;k<n;k++) {
                int i=t*hop+k-n/2;
                if (i>=0 && i<length) audio[i]+=s[k].real();
            }
        }
        for (int i=0;i<length;i++) {
            const int count=std::min(steps-1,i/hop+2)-std::max(0,i/hop-1)+1;
            audio[i]*=scale/count;
        }
        for (int i=0;i<frames;i++) {
            float sample=convert<147,160>(audio.data(),1,length,i);
            check(std::isfinite(sample));
            separated[8*i+2*part+ch]=sample;
        }
    }
    std::vector<int16_t> output(frames*8);
    for (int i=0;i<frames;i++) for (int ch=0;ch<2;ch++) {
        // Leave the reconstruction residual, including the top octave edge,
        // in melody. Unity-gain recombination preserves the original mix.
        float residual=pcm[2*i+ch];
        for (int j=0;j<4;j++) residual-=separated[8*i+2*j+ch];
        separated[i*8+6+ch]+=residual;
        for (int j=0;j<4;j++) {
            int k=8*i+2*j+ch;
            output[k]=int16_t(std::lround(std::clamp(separated[k]*32768.f,-32768.f,32767.f)));
        }
    }
    std::cout.write(reinterpret_cast<const char*>(output.data()),output.size()*2).flush();
    check(bool(std::cout));
}
}

int main() {
    try {
        runtime();
        Ort::Env env{ORT_LOGGING_LEVEL_ERROR,"Lab"};
        Ort::SessionOptions opts;
        opts.SetIntraOpNumThreads(4);
        opts.SetInterOpNumThreads(1);
        Ort::Session model(env,ORT_TSTR("scnet.int8.onnx"),opts);
        std::vector<float> pcm(frames*2);
        while (std::cin.peek()!=EOF) {
            check(bool(std::cin.read(reinterpret_cast<char*>(pcm.data()),pcm.size()*4)));
            separate(model,pcm);
        }
        return 0;
    } catch (...) { return 1; }
}
