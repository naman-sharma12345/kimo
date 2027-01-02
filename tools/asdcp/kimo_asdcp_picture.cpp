// Optional Kimo plaintext 2K/24 JP2K cinema picture Track File bridge.
// Built against the separately pinned, unmodified CineCert asdcplib 2.13.2.
// Kimo application code; asdcplib retains its upstream license.
#include "AS_DCP.h"
#include "KM_fileio.h"
#include "KM_util.h"
#include "MXF.h"
#include "Metadata.h"
#include "MDD.h"
#include <array>
#include <cstdio>
#include <cstdint>
#include <cstring>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <stdexcept>
#include <string>
#include <vector>
using namespace ASDCP;
namespace {
constexpr uint32_t max_units=96, max_frame=1302083;
void need(bool b,const char* why){if(!b)throw std::runtime_error(why);}
void ok(Result_t r,const char* why){if(!ASDCP_SUCCESS(r))throw std::runtime_error(std::string(why)+": "+r.Label());}
uint32_t units(const char* p){std::string s(p);need(!s.empty()&&s.size()<=2&&s.find_first_not_of("0123456789")==std::string::npos,"invalid edit units");auto n=std::stoul(s);need(n&&n<=max_units,"picture edit units outside bridge bound");return static_cast<uint32_t>(n);}
std::string name(const char* dir,uint32_t i){char b[32];std::snprintf(b,sizeof b,"frame_%06u.j2c",i);return (std::filesystem::u8path(dir)/b).u8string();}
std::string hex(const byte_t* d,size_t n){static constexpr char h[]="0123456789abcdef";std::string r;for(size_t i=0;i<n;i++){r.push_back(h[d[i]>>4]);r.push_back(h[d[i]&15]);}return r;}
void profile(const JP2K::PictureDescriptor& d){
 need(d.StoredWidth==2048&&d.StoredHeight==1080&&d.Rsize==3&&d.Xsize==2048&&d.Ysize==1080&&d.XOsize==0&&d.YOsize==0&&d.XTsize==2048&&d.YTsize==1080&&d.XTOsize==0&&d.YTOsize==0&&d.Csize==3,"SDK actual cinema2K descriptor geometry differs");
 for(unsigned i=0;i<3;i++)need(d.ImageComponents[i].Ssize==11&&d.ImageComponents[i].XRsize==1&&d.ImageComponents[i].YRsize==1,"SDK actual XYZ component size/precision differs");
 auto& c=d.CodingStyleDefault;need(c.Scod==1&&c.SGcod.ProgressionOrder==4&&c.SGcod.NumberOfLayers[0]==0&&c.SGcod.NumberOfLayers[1]==1&&c.SGcod.MultiCompTransform==1&&c.SPcod.DecompositionLevels==5&&c.SPcod.CodeblockWidth==3&&c.SPcod.CodeblockHeight==3&&c.SPcod.CodeblockStyle==0&&c.SPcod.Transformation==0,"SDK cinema2K coding style differs");
 for(unsigned i=0;i<6;i++)need(c.SPcod.PrecinctSize[i]==(i==0?0x77:0x88),"SDK cinema2K precinct size differs");
}
void wrap(const char* dir,const char* path,uint32_t count){
 JP2K::FrameBuffer frame;ok(frame.Capacity(max_frame),"SDK allocate native cinema frame");
 JP2K::CodestreamParser parser;JP2K::PictureDescriptor first{};
 ok(parser.OpenReadFrame(name(dir,0),frame),"SDK read actual first J2C");ok(parser.FillPictureDescriptor(first),"SDK parse actual first J2C");profile(first);
 first.EditRate=Rational(24,1);first.SampleRate=Rational(24,1);first.ContainerDuration=count;first.AspectRatio=Rational(256,135);
 WriterInfo info;Kumu::GenRandomUUID(info.AssetUUID);info.LabelSetType=LS_MXF_SMPTE;info.EncryptedEssence=false;info.UsesHMAC=false;
 JP2K::MXFWriter writer;ok(writer.OpenWrite(path,info,first),"SDK create plaintext SMPTE JP2K Track File");
 // Explicit component layout; the SDK default is an all-zero layout.
 constexpr std::array<byte_t,16> xyz{0xd8,12,0xd9,12,0xda,12};
 MXF::InterchangeObject* object=nullptr;ok(writer.OP1aHeader().GetMDObjectByType(DefaultCompositeDict().ul(MDD_RGBAEssenceDescriptor),&object),"SDK write actual RGBA descriptor");
 auto* rgba=dynamic_cast<MXF::RGBAEssenceDescriptor*>(object);need(rgba,"SDK actual picture descriptor missing");rgba->PixelLayout.Set(xyz.data());
 object=nullptr;ok(writer.OP1aHeader().GetMDObjectByType(DefaultCompositeDict().ul(MDD_JPEG2000PictureSubDescriptor),&object),"SDK write actual J2K subdescriptor");
 auto* sub=dynamic_cast<MXF::JPEG2000PictureSubDescriptor*>(object);need(sub,"SDK actual J2K subdescriptor missing");sub->J2CLayout=MXF::RGBALayout(xyz.data());
 for(uint32_t i=0;i<count;i++){
   ok(parser.OpenReadFrame(name(dir,i),frame),"SDK load actual private J2C frame");JP2K::PictureDescriptor d{};ok(parser.FillPictureDescriptor(d),"SDK parse actual J2C descriptor");profile(d);
   need(frame.Size()>0&&frame.Size()<=max_frame,"SDK frame byte count outside bound");frame.FrameNumber(i);ok(writer.WriteFrame(frame),"SDK wrap exact J2C edit unit");
 }
 ok(writer.Finalize(),"SDK finalize native picture index");
 std::cout<<"{\"operation\":\"wrap\",\"sdk_version\":\""<<Version()<<"\",\"edit_units\":"<<count<<"}\n";
}
void check_file(const std::string& file,const JP2K::FrameBuffer& f){
 std::ifstream in(file,std::ios::binary|std::ios::ate);need(in.good()&&in.tellg()==std::streamoff(f.Size()),"private J2C byte extent differs");in.seekg(0);
 std::vector<byte_t> b(f.Size());in.read(reinterpret_cast<char*>(b.data()),b.size());need(in.good()&&in.peek()==EOF&&std::memcmp(b.data(),f.RoData(),b.size())==0,"reopened actual indexed J2C bytes differ");
}
void write_file(const std::string& file,const JP2K::FrameBuffer& f){
 need(!std::filesystem::exists(std::filesystem::u8path(file)),"private extraction destination exists");std::ofstream out(file,std::ios::binary);need(out.good(),"cannot create private extracted J2C");out.write(reinterpret_cast<const char*>(f.RoData()),f.Size());out.close();need(out.good(),"short private J2C extraction");
}
void read(const char* op,const char* dir,const char* path,uint32_t count){
 Kumu::FileReaderFactory factory;JP2K::MXFReader r(factory);ok(r.OpenRead(path),"SDK reopen actual plaintext JP2K Track File");
 JP2K::PictureDescriptor d{};WriterInfo info;ok(r.FillPictureDescriptor(d),"SDK read actual indexed picture descriptor");ok(r.FillWriterInfo(info),"SDK read actual writer info");profile(d);
 need(d.EditRate==Rational(24,1)&&d.SampleRate==Rational(24,1)&&d.ContainerDuration==count&&d.AspectRatio==Rational(256,135)&&info.LabelSetType==LS_MXF_SMPTE&&!info.EncryptedEssence&&!info.UsesHMAC&&r.OPAtomIndexFooter().ContainerDuration()==count,"SDK actual native picture clock, extent, SMPTE plaintext label differs");
 MXF::InterchangeObject* object=nullptr;ok(r.OP1aHeader().GetMDObjectByType(DefaultCompositeDict().ul(MDD_RGBAEssenceDescriptor),&object),"SDK actual RGBA essence descriptor");
 auto* rgba=dynamic_cast<MXF::RGBAEssenceDescriptor*>(object);need(rgba&&!rgba->ComponentMaxRef.empty()&&rgba->ComponentMaxRef.const_get()==4095&&!rgba->ComponentMinRef.empty()&&rgba->ComponentMinRef.const_get()==0,"SDK actual XYZ component reference range differs");
 JP2K::FrameBuffer frame;ok(frame.Capacity(max_frame),"SDK allocate native reopened frame");std::vector<Kumu::fpos_t> offsets;
 for(uint32_t i=0;i<count;i++){
   Kumu::fpos_t offset=0;i8_t temporal=0,key=0;ok(r.LocateFrame(i,offset,temporal,key),"SDK locate actual indexed J2C unit");need((i==0||offset>offsets.back())&&temporal==0&&key==0,"SDK actual frame index offset or temporal mapping differs");offsets.push_back(offset);
   ok(r.ReadFrame(i,frame),"SDK read actual indexed native J2C unit");need(frame.Size()>0&&frame.Size()<=max_frame,"SDK reopened frame byte extent differs");
   if(std::string(op)=="verify")check_file(name(dir,i),frame);else write_file(name(dir,i),frame);
 }
 // Exact footer duration and separate Kimo physical KLV/index scanner prove no extra units.
 std::string uuid=hex(info.AssetUUID,16);need(uuid!=std::string(32,'0'),"SDK actual picture asset UUID is nil");ok(r.Close(),"SDK close actual picture track");
 std::cout<<"{\"operation\":\""<<op<<"\",\"sdk_version\":\""<<Version()<<"\",\"asset_uuid\":\""<<uuid<<"\",\"edit_units\":"<<count<<",\"width\":2048,\"height\":1080,\"edit_rate_num\":24,\"edit_rate_den\":1,\"components\":3,\"bits\":12,\"label_set\":\"SMPTE\",\"encrypted\":false,\"uses_hmac\":false,\"index_offsets\":[";
 for(uint32_t i=0;i<count;i++){if(i)std::cout<<',';std::cout<<offsets[i];}std::cout<<"]}\n";
}
}
int main(int argc,char** argv){try{
 need(std::string(Version())=="2.13.2","unsupported asdcplib SDK version");need(argc==5,"usage: kimo_asdcp_picture wrap|verify|extract codestream-directory picture.mxf edit_units");auto n=units(argv[4]);std::string op(argv[1]);
 if(op=="wrap")wrap(argv[2],argv[3],n);else if(op=="verify"||op=="extract")read(argv[1],argv[2],argv[3],n);else throw std::runtime_error("unsupported picture bridge operation");return 0;
 }catch(const std::exception& e){std::cerr<<"Kimo AS-DCP picture bridge: "<<e.what()<<'\n';return 1;}}
