#ifndef BULB_H
#define BULB_H
#include <stdint.h>
#ifdef __cplusplus
extern "C" {
#endif
typedef uint64_t Bulb;
uint32_t bulb_abi_version(void);
Bulb bulb_create(uint32_t rate,uint32_t channels);
int32_t bulb_destroy(Bulb);
int32_t bulb_reset(Bulb);
int32_t bulb_source_gain(Bulb,float gain);
int32_t bulb_pcm(Bulb,const float *interleaved,uint32_t frames);
int32_t bulb_controls(Bulb,const float values[10]);
int32_t bulb_latest(Bulb,uint64_t *tick,float values[10]);
int32_t bulb_sample(Bulb,uint64_t time_us,float width_over_height,float uniforms[64]);
#ifdef __cplusplus
}
#endif
#endif
