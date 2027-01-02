/* Independent public OpenJPEG SDK reader for W37 proof, not engine code.
 * Compile against reviewed OpenJPEG v2.5.3 headers and native library.
 * Outputs canonical unsigned XYZ12 component words in raster RGB-like
 * component order, little-endian u16, without colour conversion/rescale.
 */
#include <openjpeg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
static int warned=0;
static void failure(const char *message,void *unused){(void)unused;warned=1;fputs(message,stderr);}
int main(int argc,char **argv){
    if(argc!=2||strcmp(opj_version(),"2.5.3"))return 2;
    opj_codec_t *codec=opj_create_decompress(OPJ_CODEC_J2K);
    opj_stream_t *stream=opj_stream_create_default_file_stream(argv[1],OPJ_TRUE);
    opj_image_t *im=NULL;int rc=1;
    if(!codec||!stream)goto done;
    opj_set_error_handler(codec,failure,NULL);opj_set_warning_handler(codec,failure,NULL);
    opj_dparameters_t param;opj_set_default_decoder_parameters(&param);
    if(!opj_setup_decoder(codec,&param)||!opj_read_header(stream,codec,&im)||!im||warned)goto done;
    if(im->x0||im->y0||im->x1!=2048||im->y1!=1080||im->numcomps!=3)goto done;
    for(unsigned c=0;c<3;c++){
        opj_image_comp_t *q=&im->comps[c];
        if(q->w!=2048||q->h!=1080||q->dx!=1||q->dy!=1||q->x0||q->y0||q->prec!=12||q->sgnd)goto done;
    }
    if(!opj_decode(codec,stream,im)||!opj_end_decompress(codec,stream)||warned)goto done;
    unsigned char row[2048*6];
    for(unsigned y=0;y<1080;y++){
        for(unsigned x=0;x<2048;x++)for(unsigned c=0;c<3;c++){
            OPJ_INT32 v=im->comps[c].data[y*2048+x];if(v<0||v>4095)goto done;
            row[6*x+2*c]=(unsigned char)(v&255);row[6*x+2*c+1]=(unsigned char)(v>>8);
        }
        if(fwrite(row,1,sizeof row,stdout)!=sizeof row)goto done;
    }
    if(fflush(stdout)==0)rc=0;
done:if(im)opj_image_destroy(im);if(stream)opj_stream_destroy(stream);if(codec)opj_destroy_codec(codec);return rc;
}
