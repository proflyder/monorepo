#include <jni.h>
#include <stdlib.h>
#include "bulb.h"
#define API(name) Java_app_bulb_Motion_##name
JNIEXPORT jlong JNICALL API(create)(JNIEnv *env,jobject self,jint rate,jint channels) {
    if (rate==0 && channels==0) return (jlong)bulb_create(0,0);
    if ((rate!=44100 && rate!=48000)||(channels!=1 && channels!=2)) return 0;
    return (jlong)bulb_create(rate,channels);
}
JNIEXPORT jint JNICALL API(gainNative)(JNIEnv *env,jobject self,jlong id,jfloat gain) {
    return bulb_source_gain(id,gain);
}
JNIEXPORT jint JNICALL API(closeNative)(JNIEnv *env,jobject self,jlong id) {
    return bulb_destroy(id);
}
JNIEXPORT jint JNICALL API(resetNative)(JNIEnv *env,jobject self,jlong id) {
    return bulb_reset(id);
}
JNIEXPORT jint JNICALL API(pushNative)(JNIEnv *env,jobject self,jlong id,jfloatArray data,jint frames) {
    if (!data || frames<=0 || frames>48000) return -1;
    if ((*env)->GetArrayLength(env,data)<2*frames) return -1;
    jfloat *p=(*env)->GetFloatArrayElements(env,data,NULL);
    if (!p) return -1;
    int status=bulb_pcm(id,p,frames);
    (*env)->ReleaseFloatArrayElements(env,data,p,JNI_ABORT);
    return status;
}
JNIEXPORT jint JNICALL API(controlsNative)(JNIEnv *env,jobject self,jlong id,jfloatArray values) {
    if (!values || (*env)->GetArrayLength(env,values)<10) return -1;
    float input[10];
    (*env)->GetFloatArrayRegion(env,values,0,10,input);
    return bulb_controls(id,input);
}
JNIEXPORT jint JNICALL API(sampleNative)(JNIEnv *env,jobject self,jlong id,jlong us,jfloat aspect,jfloatArray output) {
    if (!output || us<0 || (*env)->GetArrayLength(env,output)<64) return -1;
    float state[64];
    int status=bulb_sample(id,(uint64_t)us,aspect,state);
    if (!status) (*env)->SetFloatArrayRegion(env,output,0,64,state);
    return status;
}
JNIEXPORT jint JNICALL API(gapNative)(JNIEnv *env,jobject self,jlong id) {
    return bulb_gap(id);
}
JNIEXPORT jint JNICALL API(lookNative)(JNIEnv *env,jobject self,jlong id,jfloatArray values) {
    if (!values || (*env)->GetArrayLength(env,values)!=6) return -1;
    float look[6];
    (*env)->GetFloatArrayRegion(env,values,0,6,look);
    return bulb_look(id,look);
}
JNIEXPORT jint JNICALL API(paletteNative)(JNIEnv *env,jobject self,jlong id,jfloatArray values,jint fade) {
    if (!values || fade<0 || (*env)->GetArrayLength(env,values)!=9) return -1;
    float rgb[9];
    (*env)->GetFloatArrayRegion(env,values,0,9,rgb);
    return bulb_palette(id,rgb,(uint32_t)fade);
}
JNIEXPORT jint JNICALL API(trackNative)(JNIEnv *env,jobject self,jlong id,jbyteArray key,jboolean playing,jfloat loudness) {
    if (!key) return -1;
    jsize len=(*env)->GetArrayLength(env,key);
    jbyte *bytes=(*env)->GetByteArrayElements(env,key,NULL);
    if (!bytes && len>0) return -1;
    int status=bulb_track(id,(const uint8_t*)bytes,(uint32_t)len,playing?1:0,loudness);
    if (bytes) (*env)->ReleaseByteArrayElements(env,key,bytes,JNI_ABORT);
    return status;
}
JNIEXPORT jint JNICALL API(artworkNative)(JNIEnv *env,jobject self,jlong id,jintArray argb,jint width,jint height) {
    if (!argb || width<=0 || height<=0 || width>256 || height>256) return -1;
    if ((*env)->GetArrayLength(env,argb)!=width*height) return -1;
    jint *pixels=(*env)->GetIntArrayElements(env,argb,NULL);
    if (!pixels) return -1;
    uint8_t *rgba=malloc((size_t)width*height*4);
    if (!rgba) {
        (*env)->ReleaseIntArrayElements(env,argb,pixels,JNI_ABORT);
        return -1;
    }
    for (jint i=0;i<width*height;i++) {
        uint32_t c=(uint32_t)pixels[i];
        rgba[i*4]=(c>>16)&255;
        rgba[i*4+1]=(c>>8)&255;
        rgba[i*4+2]=c&255;
        rgba[i*4+3]=(c>>24)&255;
    }
    (*env)->ReleaseIntArrayElements(env,argb,pixels,JNI_ABORT);
    int status=bulb_artwork(id,rgba,(uint32_t)width,(uint32_t)height);
    free(rgba);
    return status;
}
JNIEXPORT jint JNICALL Java_app_bulb_Motion_spillNative(JNIEnv *env,jclass type,jfloatArray uniforms,jfloatArray place,jfloatArray output) {
    if (!uniforms || !place || !output) return -1;
    if ((*env)->GetArrayLength(env,uniforms)<64 || (*env)->GetArrayLength(env,place)!=4 || (*env)->GetArrayLength(env,output)<64) return -1;
    float in[64],where[4],out[64];
    (*env)->GetFloatArrayRegion(env,uniforms,0,64,in);
    (*env)->GetFloatArrayRegion(env,place,0,4,where);
    int status=bulb_spill(in,where,out);
    if (!status) (*env)->SetFloatArrayRegion(env,output,0,64,out);
    return status;
}
