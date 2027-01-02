// Optional Kimo plaintext cinema sound bridge.
// Build against the pinned, unmodified CineCert AS-DCP Lib 2.13.2.
// This application code is Kimo's; the SDK retains its upstream license.
#include "AS_DCP.h"
#include "KM_fileio.h"
#include "KM_util.h"
#include "MXF.h"
#include "Metadata.h"
#include "MDD.h"
#include <array>
#include <cstdint>
#include <cstring>
#include <fstream>
#include <iostream>
#include <stdexcept>
#include <string>
#include <vector>
using namespace ASDCP;
namespace {
constexpr uint32_t frame_bytes = 36000;
constexpr uint32_t max_units = 60000; // 2500 seconds, <= 2.16 GB raw
constexpr std::array<byte_t,16> assignment{0x06,0x0e,0x2b,0x34,0x04,0x01,0x01,0x0b,0x04,0x02,0x02,0x10,0x03,0x01,0x01,0x00};

void require(bool condition,const char* what) {
    if(!condition) throw std::runtime_error(what);
}
void ok(Result_t r,const char* what) {
    if(!ASDCP_SUCCESS(r)) throw std::runtime_error(std::string(what)+": "+r.Label());
}
uint32_t parse_units(const char* arg) {
    std::string s(arg);
    require(!s.empty() && s.size()<=5 && s.find_first_not_of("0123456789")==std::string::npos,"invalid edit unit count");
    auto n=std::stoul(s);
    require(n>0 && n<=max_units,"edit unit count outside pinned bridge bound");
    return static_cast<uint32_t>(n);
}
std::ifstream essence(const char* path,uint32_t units) {
    std::ifstream f(path,std::ios::binary|std::ios::ate);
    require(f.good(),"cannot open private native raw PCM");
    require(f.tellg()==std::streamoff(uint64_t(units)*frame_bytes),"raw PCM length is not exact whole edit units");
    f.seekg(0);
    return f;
}
void read(std::ifstream& f,byte_t* dst) {
    f.read(reinterpret_cast<char*>(dst),frame_bytes);
    require(f.good() && f.gcount()==frame_bytes,"short private PCM edit unit");
}
std::string hex(const byte_t* data,size_t n) {
    static constexpr char h[]="0123456789abcdef";
    std::string out;out.reserve(n*2);
    for(size_t i=0;i<n;i++){out.push_back(h[data[i]>>4]);out.push_back(h[data[i]&15]);}
    return out;
}
void wrap(const char* raw,const char* path,uint32_t units) {
    auto f=essence(raw,units);
    WriterInfo info;
    Kumu::GenRandomUUID(info.AssetUUID);
    info.LabelSetType=LS_MXF_SMPTE;
    info.EncryptedEssence=false;info.UsesHMAC=false;
    PCM::AudioDescriptor d{};
    d.EditRate=Rational(24,1);d.AudioSamplingRate=Rational(48000,1);
    d.Locked=0;d.ChannelCount=6;d.QuantizationBits=24;
    d.BlockAlign=18;d.AvgBps=864000;d.LinkedTrackID=0;
    d.ContainerDuration=units;d.ChannelFormat=PCM::CF_CFG_1;
    PCM::MXFWriter writer;
    ok(writer.OpenWrite(path,info,d),"SDK create SMPTE sound track");
    PCM::FrameBuffer frame;
    ok(frame.Capacity(frame_bytes),"SDK allocate PCM edit unit");
    for(uint32_t i=0;i<units;++i) {
        read(f,frame.Data());frame.Size(frame_bytes);frame.FrameNumber(i);
        ok(writer.WriteFrame(frame),"SDK write unencrypted PCM edit unit");
    }
    require(f.peek()==EOF,"PCM grew during wrap");
    ok(writer.Finalize(),"SDK finalize sound track index");
    std::cout<<"{\"operation\":\"wrap\",\"sdk_version\":\""<<Version()<<"\",\"edit_units\":"<<units<<"}\n";
}
void verify(const char* raw,const char* path,uint32_t units) {
    auto f=essence(raw,units);
    Kumu::FileReaderFactory factory;
    PCM::MXFReader reader(factory);
    ok(reader.OpenRead(path),"SDK reopen actual MXF");
    PCM::AudioDescriptor d{};WriterInfo info;
    ok(reader.FillAudioDescriptor(d),"SDK read actual audio descriptor");
    ok(reader.FillWriterInfo(info),"SDK read actual writer info");
    require(d.EditRate==Rational(24,1)&&d.AudioSamplingRate==Rational(48000,1)&&d.Locked==0&&d.ChannelCount==6&&
            d.QuantizationBits==24&&d.BlockAlign==18&&d.AvgBps==864000&&d.ContainerDuration==units&&
            d.ChannelFormat==PCM::CF_CFG_1&&info.LabelSetType==LS_MXF_SMPTE&&!info.EncryptedEssence&&!info.UsesHMAC,
            "actual SDK descriptor, SMPTE label or plaintext contract differs");
    MXF::InterchangeObject* object=nullptr;
    ok(reader.OP1aHeader().GetMDObjectByType(DefaultCompositeDict().ul(MDD_WaveAudioDescriptor),&object),"SDK actual WaveAudioDescriptor");
    auto* wave=dynamic_cast<MXF::WaveAudioDescriptor*>(object);
    require(wave&&!wave->ChannelAssignment.empty()&&
            std::memcmp(wave->ChannelAssignment.const_get().Value(),assignment.data(),16)==0,
            "actual WaveAudioDescriptor ChannelAssignment UL differs");
    PCM::FrameBuffer frame;ok(frame.Capacity(frame_bytes),"SDK allocate reopened edit unit");
    std::vector<byte_t> expected(frame_bytes);
    Kumu::fpos_t last=0;
    for(uint32_t i=0;i<units;++i){
        read(f,expected.data());
        Kumu::fpos_t offset=0;i8_t temporal=0,keyframe=0;
        ok(reader.LocateFrame(i,offset,temporal,keyframe),"SDK locate indexed edit unit");
        require(i==0||offset>last,"SDK returned nonincreasing edit unit offsets");
        last=offset;
        ok(reader.ReadFrame(i,frame),"SDK read actual indexed edit unit");
        require(frame.Size()==frame_bytes&&std::memcmp(frame.RoData(),expected.data(),frame_bytes)==0,
                "actual SDK indexed PCM edit-unit words differ");
    }
    require(f.peek()==EOF,"PCM grew during verification");
    const std::string uuid=hex(info.AssetUUID,16);
    require(uuid!=std::string(32,'0'),"actual sound asset UUID is nil");
    const auto label=hex(wave->ChannelAssignment.const_get().Value(),16);
    ok(reader.Close(),"SDK close verified sound track");
    std::cout<<"{\"operation\":\"verify\",\"sdk_version\":\""<<Version()<<"\",\"asset_uuid\":\""<<uuid
             <<"\",\"edit_rate_num\":"<<d.EditRate.Numerator<<",\"edit_rate_den\":"<<d.EditRate.Denominator
             <<",\"audio_rate_num\":"<<d.AudioSamplingRate.Numerator<<",\"audio_rate_den\":"<<d.AudioSamplingRate.Denominator
             <<",\"channels\":"<<d.ChannelCount<<",\"bits\":"<<d.QuantizationBits<<",\"locked\":"<<d.Locked
             <<",\"block_align\":"<<d.BlockAlign<<",\"avg_bps\":"<<d.AvgBps<<",\"edit_units\":"<<d.ContainerDuration
             <<",\"frame_bytes\":"<<frame_bytes<<",\"channel_assignment_ul\":\""<<label
             <<"\",\"label_set\":\"SMPTE\",\"encrypted\":false,\"uses_hmac\":false,\"all_indexed_words_verified\":true}\n";
}
}
int main(int argc,char** argv) {
    try {
        require(std::string(Version())=="2.13.2","unsupported AS-DCP SDK version");
        require(argc==5,"usage: kimo_asdcp_sound wrap|verify raw.pcm sound.mxf edit_units");
        const auto units=parse_units(argv[4]);
        if(std::string(argv[1])=="wrap")wrap(argv[2],argv[3],units);
        else if(std::string(argv[1])=="verify")verify(argv[2],argv[3],units);
        else throw std::runtime_error("unsupported bridge operation");
        return 0;
    } catch(const std::exception& e) {
        std::cerr<<"Kimo AS-DCP bridge: "<<e.what()<<"\n";
        return 1;
    }
}
