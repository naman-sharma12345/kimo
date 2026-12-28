// Native OCIO CPU adapter. No global/current config or environment mutation.
#include <OpenColorIO/OpenColorIO.h>
#if OCIO_VERSION_MAJOR != 2
#error "Kimo native OCIO adapter requires OpenColorIO 2"
#endif
#include <sstream>
#include <string>
#include <vector>
#include <memory>
#include <cstring>
#include <stdexcept>
namespace OCIO = OCIO_NAMESPACE;
struct KimoConfig { OCIO::ConstConfigRcPtr config; std::vector<std::string> spaces, displays, views; bool pinned=false; };
struct KimoProcessor { OCIO::ConstCPUProcessorRcPtr cpu; };
static void error(char *out, size_t cap, const char *message) noexcept {
    if (cap) { std::strncpy(out, message, cap - 1); out[cap - 1] = 0; }
}
static bool context_marker(const char *s) {
    return s && (std::strchr(s,'$') || std::strchr(s,'%'));
}
static void check_transform(const OCIO::ConstTransformRcPtr &t, unsigned depth=0, bool pinned=false) {
    if (!t) return;
    if (depth > 32) throw std::runtime_error("OCIO transform nesting limit");
    if (t->getTransformType() == OCIO::TRANSFORM_TYPE_FILE)
        throw std::runtime_error("external FileTransform disabled: self-contained configs only");
    if (pinned) {
        auto cs=OCIO_DYNAMIC_POINTER_CAST<const OCIO::ColorSpaceTransform>(t);
        auto look=OCIO_DYNAMIC_POINTER_CAST<const OCIO::LookTransform>(t);
        auto view=OCIO_DYNAMIC_POINTER_CAST<const OCIO::DisplayViewTransform>(t);
        if ((cs && (context_marker(cs->getSrc()) || context_marker(cs->getDst())))
            || (look && (context_marker(look->getSrc()) || context_marker(look->getDst()) || context_marker(look->getLooks())))
            || (view && (context_marker(view->getSrc()) || context_marker(view->getDisplay()) || context_marker(view->getView()))))
            throw std::runtime_error("pinned OCIO requires static transform names; no context substitution");
    }
    auto group = OCIO_DYNAMIC_POINTER_CAST<const OCIO::GroupTransform>(t);
    if (group) {
        if (group->getNumTransforms() > 4096) throw std::runtime_error("OCIO group size limit");
        for (int i=0;i<group->getNumTransforms();++i) check_transform(group->getTransform(i), depth+1, pinned);
    }
}
extern "C" {
const char *kimo_ocio_version() noexcept { return OCIO::GetVersion(); }
static void *kimo_ocio_load_impl(const char *text, char *err, size_t cap, bool pinned) noexcept {
    try {
        std::istringstream stream(text);
        auto c = OCIO::Config::CreateFromStream(stream)->createEditableCopy();
        if (pinned && (c->getNumEnvironmentVars()!=0 || (c->getSearchPath() && *c->getSearchPath())))
            throw std::runtime_error("pinned OCIO requires empty environment and search_path; no external context");
        c->clearEnvironmentVars(); c->setSearchPath(""); c->setWorkingDir("");
        // Listing must not depend on OCIO_ACTIVE_DISPLAYS/VIEWS in the process environment.
        c->setActiveDisplays(""); c->setActiveViews("");
        int count = c->getNumColorSpaces(OCIO::SEARCH_REFERENCE_SPACE_ALL, OCIO::COLORSPACE_ALL);
        if (count > 4096 || c->getNumLooks()>4096 || c->getNumNamedTransforms(OCIO::NAMEDTRANSFORM_ALL)>4096 || c->getNumViewTransforms()>4096)
            throw std::runtime_error("OCIO catalog size limit");
        auto result = std::make_unique<KimoConfig>(); result->pinned=pinned;
        for (int i=0;i<count;++i) {
            auto name=c->getColorSpaceNameByIndex(OCIO::SEARCH_REFERENCE_SPACE_ALL, OCIO::COLORSPACE_ALL, i);
            auto space=c->getColorSpace(name);
            check_transform(space->getTransform(OCIO::COLORSPACE_DIR_TO_REFERENCE), 0, pinned);
            check_transform(space->getTransform(OCIO::COLORSPACE_DIR_FROM_REFERENCE), 0, pinned);
            result->spaces.emplace_back(name);
        }
        for (int i=0;i<c->getNumLooks();++i) {
            auto look=c->getLook(c->getLookNameByIndex(i));
            check_transform(look->getTransform(), 0, pinned); check_transform(look->getInverseTransform(), 0, pinned);
        }
        for (int i=0;i<c->getNumNamedTransforms(OCIO::NAMEDTRANSFORM_ALL);++i) {
            auto t=c->getNamedTransform(c->getNamedTransformNameByIndex(OCIO::NAMEDTRANSFORM_ALL, i));
            check_transform(t->getTransform(OCIO::TRANSFORM_DIR_FORWARD), 0, pinned);
            check_transform(t->getTransform(OCIO::TRANSFORM_DIR_INVERSE), 0, pinned);
        }
        for (int i=0;i<c->getNumViewTransforms();++i) {
            auto t=c->getViewTransform(c->getViewTransformNameByIndex(i));
            check_transform(t->getTransform(OCIO::VIEWTRANSFORM_DIR_TO_REFERENCE), 0, pinned);
            check_transform(t->getTransform(OCIO::VIEWTRANSFORM_DIR_FROM_REFERENCE), 0, pinned);
        }
        c->validate();
        if(c->getNumDisplaysAll()>4096) throw std::runtime_error("OCIO display count limit");
        for (int i=0;i<c->getNumDisplaysAll();++i) {
            const char *d=c->getDisplayAll(i);
            if(c->getNumViews(d)>4096) throw std::runtime_error("OCIO view count limit");
            for(int j=0;j<c->getNumViews(d);++j) {
                result->displays.emplace_back(d); result->views.emplace_back(c->getView(d,j));
            }
        }
        result->config=c; return result.release();
    } catch(const std::exception &e) { error(err,cap,e.what()); }
      catch(...) { error(err,cap,"unknown OCIO load error"); }
    return nullptr;
}
void *kimo_ocio_load(const char *text, char *err, size_t cap) noexcept {
    return kimo_ocio_load_impl(text,err,cap,false);
}
void *kimo_ocio_load_pinned(const char *text, char *err, size_t cap) noexcept {
    return kimo_ocio_load_impl(text,err,cap,true);
}
void kimo_ocio_config_free(void *p) noexcept { delete static_cast<KimoConfig*>(p); }
size_t kimo_ocio_count(const void *p, int catalog) noexcept {
    auto c=static_cast<const KimoConfig*>(p); return catalog==0 ? c->spaces.size() : c->views.size();
}
const char *kimo_ocio_name(const void *p, int catalog, size_t i) noexcept {
    auto c=static_cast<const KimoConfig*>(p);
    auto &v=catalog==0 ? c->spaces : catalog==1 ? c->displays : c->views;
    return i<v.size() ? v[i].c_str() : "";
}
void *kimo_ocio_processor(const void *p, const char *src, const char *dst, char *err, size_t cap) noexcept {
    try {
        auto c=static_cast<const KimoConfig*>(p);
        if(!c->config->getColorSpace(src) || !c->config->getColorSpace(dst))
            throw std::runtime_error("unknown OCIO colorspace");
        auto result=std::make_unique<KimoProcessor>();
        // Disable approximate optimized CPU math for reproducible reference comparisons.
        result->cpu=c->config->getProcessor(src,dst)->getOptimizedCPUProcessor(OCIO::OPTIMIZATION_NONE);
        return result.release();
    } catch(const std::exception &e) { error(err,cap,e.what()); }
      catch(...) { error(err,cap,"unknown OCIO processor error"); }
    return nullptr;
}
void *kimo_ocio_display_processor(const void *p, const char *src, const char *display, const char *view, char *err, size_t cap) noexcept {
    try {
        auto c=static_cast<const KimoConfig*>(p);
        if(!c->config->getColorSpace(src)) throw std::runtime_error("unknown OCIO source colorspace");
        bool found=false;
        for(int i=0;i<c->config->getNumDisplaysAll();++i) {
            const char *d=c->config->getDisplayAll(i);
            if(std::strcmp(d,display)!=0) continue;
            for(int j=0;j<c->config->getNumViews(d);++j)
                if(std::strcmp(c->config->getView(d,j),view)==0) found=true;
        }
        if(!found) throw std::runtime_error("unknown OCIO display/view pair");
        auto transform=OCIO::DisplayViewTransform::Create();
        transform->setSrc(src); transform->setDisplay(display); transform->setView(view);
        transform->setLooksBypass(false);
        auto result=std::make_unique<KimoProcessor>();
        if (c->pinned) {
            // Restrict the explicit source to a real listed colorspace,
            // not a role alias, default-rule fallback or non-color data.
            bool exact_source=false;
            for(const auto &space:c->spaces) if(space==src) {exact_source=true;break;}
            if(!exact_source || c->config->getColorSpace(src)->isData())
                throw std::runtime_error("pinned OCIO requires exact listed non-data source colorspace");
            if (context_marker(src)||context_marker(display)||context_marker(view))
                throw std::runtime_error("pinned OCIO requires literal source/display/view names");
            auto context=OCIO::Context::Create();
            context->setEnvironmentMode(OCIO::ENV_ENVIRONMENT_LOAD_PREDEFINED);
            context->clearStringVars(); context->setSearchPath(""); context->setWorkingDir("");
            result->cpu=c->config->getProcessor(context, transform, OCIO::TRANSFORM_DIR_FORWARD)->getOptimizedCPUProcessor(OCIO::OPTIMIZATION_NONE);
        } else {
            result->cpu=c->config->getProcessor(transform)->getOptimizedCPUProcessor(OCIO::OPTIMIZATION_NONE);
        }
        return result.release();
    } catch(const std::exception &e) { error(err,cap,e.what()); }
      catch(...) { error(err,cap,"unknown OCIO display processor error"); }
    return nullptr;
}
// For the explicitly declared PQ view, terminate the OCIO pipeline in an
// exact, nondata display-reference linear space with no further colorspace
// transform. This is a structural contract, not an inference of its physical
// gamut/units or creative ViewTransform math from a name or encoding label.
void *kimo_ocio_pinned_linear_display_processor(const void *p, const char *src, const char *display, const char *view, const char *output_space, char *err, size_t cap) noexcept {
    try {
        auto c=static_cast<const KimoConfig*>(p);
        if (!c->pinned || context_marker(output_space)) throw std::runtime_error("pinned PQ requires literal display-linear destination");
        auto input=c->config->getColorSpace(src);
        if (!input || input->isData() || input->getReferenceSpaceType()!=OCIO::REFERENCE_SPACE_SCENE ||
            !input->getEncoding() || std::strcmp(input->getEncoding(),"scene-linear")!=0)
            throw std::runtime_error("pinned PQ requires declared nondata scene-reference scene-linear source space");
        const char *target=c->config->getDisplayViewColorSpaceName(display,view);
        if (!target || std::strcmp(target,output_space)!=0) throw std::runtime_error("pinned PQ output space must be the exact selected display/view destination");
        bool listed=false;
        for (const auto &name:c->spaces) if(name==output_space){listed=true;break;}
        auto space=c->config->getColorSpace(output_space);
        if (!listed || !space || space->isData() || space->getReferenceSpaceType()!=OCIO::REFERENCE_SPACE_DISPLAY ||
            !space->getEncoding() || std::strcmp(space->getEncoding(),"display-linear")!=0 ||
            space->getTransform(OCIO::COLORSPACE_DIR_TO_REFERENCE) || space->getTransform(OCIO::COLORSPACE_DIR_FROM_REFERENCE))
            throw std::runtime_error("pinned PQ requires exact nondata display-reference display-linear identity destination (no destination encoding transform)");
        const char *view_name=c->config->getDisplayViewTransformName(display,view);
        auto vt=view_name && *view_name ? c->config->getViewTransform(view_name) : OCIO::ConstViewTransformRcPtr();
        if (!view_name || !*view_name || context_marker(view_name) || !vt || std::strcmp(vt->getName(),view_name)!=0 ||
            vt->getReferenceSpaceType()!=OCIO::REFERENCE_SPACE_SCENE || !vt->getTransform(OCIO::VIEWTRANSFORM_DIR_FROM_REFERENCE))
            throw std::runtime_error("pinned PQ requires an explicit forward scene-to-display ViewTransform");
        return kimo_ocio_display_processor(p,src,display,view,err,cap);
    } catch(const std::exception &e) { error(err,cap,e.what()); }
      catch(...) { error(err,cap,"unknown OCIO linear display processor error"); }
    return nullptr;
}
void *kimo_ocio_cdl(const double *slope,const double *offset,const double *power,double sat,char *err,size_t cap) noexcept {
 try{auto t=OCIO::CDLTransform::Create();t->setSlope(slope);t->setOffset(offset);t->setPower(power);t->setSat(sat);t->setStyle(OCIO::CDL_ASC);auto r=std::make_unique<KimoProcessor>();r->cpu=OCIO::Config::CreateRaw()->getProcessor(t)->getOptimizedCPUProcessor(OCIO::OPTIMIZATION_NONE);return r.release();}
 catch(const std::exception &e){error(err,cap,e.what());}catch(...){error(err,cap,"unknown nativeCDLerror");}return nullptr;
}
void kimo_ocio_processor_free(void *p) noexcept { delete static_cast<KimoProcessor*>(p); }
int kimo_ocio_noop(const void *p) noexcept { return static_cast<const KimoProcessor*>(p)->cpu->isNoOp(); }
int kimo_ocio_apply(const void *p, float *rgba, size_t pixels, char *err, size_t cap) noexcept {
    try {
        auto cpu=static_cast<const KimoProcessor*>(p)->cpu;
        // RGB-only: alpha is bit-preserved, even if a config embeds alpha matrix terms.
        if(!cpu->isNoOp()) for(size_t i=0;i<pixels;++i) cpu->applyRGB(rgba+4*i);
        return 1;
    } catch(const std::exception &e) { error(err,cap,e.what()); }
      catch(...) { error(err,cap,"unknown OCIO apply error"); }
    return 0;
}
}
