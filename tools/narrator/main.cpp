// Offline, single-purpose Lab sibling. Protocol: u32 LE + JSON in, u32 LE +
// JSON + mono s16 LE out. Optional voice data is a fixed-size stdin prefix.
#define ORT_API_MANUAL_INIT
#include <onnxruntime_cxx_api.h>
#include <json.hpp>
#include <algorithm>
#include <array>
#include <cmath>
#include <fstream>
#include <iostream>
#include <sstream>
#ifdef _WIN32
#include <fcntl.h>
#include <io.h>
#include <windows.h>
#else
#include <dlfcn.h>
#endif

namespace {
using json = nlohmann::json;
using Tokens = std::vector<int64_t>;

// Expose only the failed operation as a process status. No documents,
// model diagnostics, file paths or input-derived data leave the worker.
enum Stage : int {
    runtime_load = 10, session_create = 11, dictionary_load = 12,
    request_read = 20, request_validate = 21, tokenize = 22, voice_read = 23,
    inference = 30, output_shape = 31, token_duration = 32, word_alignment = 33,
    pcm_validate = 34, packet_write = 35
};
Stage stage = runtime_load;
void check(bool valid) {
    if (!valid) throw std::runtime_error("invalid narration data");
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

struct Speech {
    Ort::Env env{ORT_LOGGING_LEVEL_FATAL, "Lab"};
    static Ort::SessionOptions options() {
        Ort::SessionOptions opts;
        opts.SetIntraOpNumThreads(2);
        return opts;
    }
    Ort::Session session{env, ORT_TSTR("kokoro.onnx"), options()};
    Ort::MemoryInfo cpu = Ort::MemoryInfo::CreateCpu(OrtArenaAllocator, OrtMemTypeDefault);
    using Style = std::array<float,256>;
    std::vector<Style> styles{510};
    const bool michael;
    json lexicon;
    explicit Speech(bool optional) : michael(optional) {
        stage = voice_read;
        std::ifstream packaged;
        if (!michael) packaged.open("af_heart.bin", std::ios::binary);
        std::istream& input = michael ? std::cin : packaged;
        check(static_cast<bool>(input.read(reinterpret_cast<char*>(styles.data()), styles.size()*sizeof(Style))));
        stage = dictionary_load;
        lexicon = json::parse(std::ifstream("lexicon.json"));
    }
    static constexpr int64_t space = 16;

    Tokens word(const std::string& original) const {
        Tokens ids;
        std::string key;
        // Out-of-dictionary names are spelled out rather than silently omitted.
        auto emit = [&](const std::string& k) {
            const auto& phones = lexicon.at(k);
            ids.insert(ids.end(), phones.begin(), phones.end());
        };
        auto flush = [&] {
            if (!key.empty()) {
                if (lexicon.contains(key)) emit(key);
                else for (char c : key) if (c != '\'') emit(std::string(1,c));
                key.clear();
            }
        };
        check(original.size() <= 512);
        for (unsigned char c : original) {
            if (c >= 'A' && c <= 'Z') c += 'a' - 'A';
            if ((c >= 'a' && c <= 'z') || c == '\'') key += static_cast<char>(c);
            else {
                flush();
                if (c >= '0' && c <= '9') emit(std::string(1,static_cast<char>(c)));
                else if (c == '.' || c == ',' || c == '!' || c == '?' || c == ':' || c == ';')
                    emit(std::string(1,static_cast<char>(c)));
            }
        }
        flush();
        if (ids.empty()) emit(",");
        check(ids.size() <= 180);
        return ids;
    }

    void send(Tokens& tokens, json& words, float speed, bool last) {
        // Token zero is used on both sides of every utterance.
        const size_t phonemes = tokens.size()-1;
        check(phonemes && phonemes <= 180 && !words.empty());
        auto style = styles.at(phonemes);
        tokens.push_back(0);
        int64_t input_shape[]{1,static_cast<int64_t>(tokens.size())};
        int64_t style_shape[]{1,256};
        int64_t speed_shape[]{1};
        Ort::Value inputs[]{
            Ort::Value::CreateTensor<int64_t>(cpu,tokens.data(),tokens.size(),input_shape,2),
            Ort::Value::CreateTensor<float>(cpu,style.data(),style.size(),style_shape,2),
            Ort::Value::CreateTensor<float>(cpu,&speed,1,speed_shape,1)
        };
        const char* names[]{"input_ids","style","speed"};
        const char* outputs[]{"waveform","/encoder/Gather_output_0"};
        stage = inference;
        auto out = session.Run(Ort::RunOptions{nullptr}, names, inputs, 3, outputs, 2);
        stage = output_shape;
        auto count = out[0].GetTensorTypeAndShapeInfo().GetElementCount();
        check(count && count <= 480000 && out[1].GetTensorTypeAndShapeInfo().GetElementCount()==tokens.size());
        auto times = out[1].GetTensorData<int64_t>();
        auto samples = out[0].GetTensorData<float>();
        stage = token_duration;
        std::vector<uint64_t> frames{0};
        for (size_t i=0; i<tokens.size(); ++i) {
            check(times[i]>0 && times[i]<=800);
            frames.push_back(frames.back()+600*times[i]);
        }
        stage = word_alignment;
        for (auto& w : words) {
            auto pos = frames.at(w.at("frame").get<size_t>());
            check(pos<count);
            w["frame"]=pos;
        }
        auto header = json{{"frames",count},{"words",words},{"last",last}}.dump();
        check(header.size()<=131072);
        uint32_t len=static_cast<uint32_t>(header.size());
        stage = pcm_validate;
        std::vector<int16_t> pcm(count);
        for(size_t i=0;i<count;i++) {
            check(std::isfinite(samples[i]));
            pcm[i]=static_cast<int16_t>(std::clamp(samples[i],-1.f,1.f)*32767);
        }
        stage = packet_write;
        std::cout.write(reinterpret_cast<const char*>(&len),4);
        std::cout.write(header.data(),len);
        std::cout.write(reinterpret_cast<const char*>(pcm.data()),pcm.size()*2);
        std::cout.flush();
        check(std::cout.good());
    }

    void paragraph(const json& request) {
        stage = request_validate;
        float speed = request.at("speed").get<float>();
        check(speed>=0.75f && speed<=1.5f && request.at("rate")==24000 && request.at("voice")==(michael ? "am_michael" : "af_heart"));
        std::istringstream text(request.at("text").get<std::string>());
        std::string raw;
        Tokens tokens{0};
        auto words = json::array();
        while (text >> raw) {
            stage = tokenize;
            auto ids=word(raw);
            if (!words.empty() && (tokens.size()+ids.size()>180 || words.size()>=24)) {
                send(tokens,words,speed,false);
                tokens={0};
                words.clear();
            }
            if (!words.empty()) tokens.push_back(space);
            words.push_back({{"w",raw},{"frame",tokens.size()}});
            tokens.insert(tokens.end(),ids.begin(),ids.end());
        }
        send(tokens,words,speed,true);
    }
};
}

int main(int argc, char** argv) {
    try {
        runtime();
        stage = session_create;
        check(argc == 1 || (argc == 2 && std::string(argv[1]) == "--michael-stdin"));
        Speech speech(argc == 2);
        while (std::cin.peek()!=EOF) {
            stage = request_read;
            uint32_t size=0;
            check(static_cast<bool>(std::cin.read(reinterpret_cast<char*>(&size),4)));
            check(size>0 && size<=1048576);
            std::string request(size,'\0');
            check(static_cast<bool>(std::cin.read(request.data(),size)));
            speech.paragraph(json::parse(request));
        }
        return 0;
    } catch (...) {
        // Never echo untrusted text, file paths or runtime exceptions.
        return static_cast<int>(stage);
    }
}