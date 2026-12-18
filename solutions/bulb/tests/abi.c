#include "bulb.h"
#include <assert.h>
#include <math.h>
#include <stdio.h>
int main(void){
 assert(bulb_abi_version()==2);
 assert(bulb_create(1,2)==0);
 Bulb a=bulb_create(48000,2),b=bulb_create(0,0);
 assert(a && b && a!=b);
 float pcm[960],f[10]={0},u[64];
 for(int i=0;i<480;i++){pcm[i*2]=0.25f*sinf(i*6.283185f/480);pcm[i*2+1]=-pcm[i*2];}
 for(int i=0;i<100;i++)assert(!bulb_pcm(a,pcm,480));
 uint64_t tick=0;
 assert(!bulb_latest(a,&tick,f)&&tick==100&&f[0]>0.5f);
 assert(!bulb_sample(a,500000,1,u)&&u[4]>0.5f);
 assert(bulb_sample(a,490000,1,u)==-3);
 assert(bulb_sample(a,1000001,1,u)==-3);
 assert(!bulb_controls(b,f));
 assert(!bulb_sample(b,10000,2,u)&&u[0]==2);
 assert(!bulb_reset(a)&&!bulb_latest(a,&tick,f)&&tick==0);
 assert(!bulb_destroy(a)&&bulb_destroy(a)==-2);
 assert(bulb_source_gain(b,NAN)==-1&&bulb_source_gain(b,1.1f)==-1);
 assert(!bulb_source_gain(b,0)&&!bulb_reset(b));
 for(int i=0;i<200;i++)assert(!bulb_controls(b,f));
 assert(!bulb_sample(b,2000000,1,u)&&u[2]==0.01f&&u[1]>0);
 assert(bulb_gap(a)==-2&&!bulb_gap(b));
 const uint8_t key[]="Too Much|HONEYMOAN|";
 assert(!bulb_track(b,key,sizeof key-1,1,0.5f)&&bulb_track(b,key,1,2,0.5f)==-1);
 float look[6]={1,1,1,0.45f,1,0.5f},bad[6]={2,1,1,0.45f,1,1};
 assert(!bulb_look(b,look)&&bulb_look(b,bad)==-1);
 float rgb[9]={1,0,0,0,1,0,0,0,1};
 assert(!bulb_palette(b,rgb,0));
 rgb[0]=2;assert(bulb_palette(b,rgb,0)==-1);
 uint8_t grey[16*16*4],warm[16*16*4];
 for(int i=0;i<16*16;i++){grey[i*4]=grey[i*4+1]=grey[i*4+2]=128;grey[i*4+3]=255;warm[i*4]=240;warm[i*4+1]=90;warm[i*4+2]=20;warm[i*4+3]=255;}
 assert(bulb_artwork(b,grey,16,16)==-4&&!bulb_artwork(b,warm,16,16));
 for(int i=0;i<10;i++)assert(!bulb_gap(b));
 assert(!bulb_sample(b,2100000,1,u)&&u[46]==0.5f&&u[45]==0);
 float place[4]={0,0.26f,0.4f,1.78f},light[64];
 assert(!bulb_spill(u,place,light)&&light[16]==0&&light[17]==0.26f&&light[20]==0&&light[46]==0.5f);
 assert(!bulb_destroy(b));puts("C ABI 2 OK");
}
