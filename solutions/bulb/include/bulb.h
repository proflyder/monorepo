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
int32_t bulb_gap(Bulb);
int32_t bulb_look(Bulb,const float look[6]);
int32_t bulb_palette(Bulb,const float rgb[9],uint32_t fade_ms);
int32_t bulb_track(Bulb,const uint8_t *key,uint32_t len,uint32_t playing,float loudness);
int32_t bulb_artwork(Bulb,const uint8_t *rgba,uint32_t width,uint32_t height);
int32_t bulb_spill(const float uniforms[64],const float place[4],float spill[64]);
int32_t bulb_latest(Bulb,uint64_t *tick,float values[10]);
int32_t bulb_sample(Bulb,uint64_t time_us,float width_over_height,float uniforms[64]);
#ifdef __cplusplus
}
#endif
#endif
