#include <jni.h>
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
