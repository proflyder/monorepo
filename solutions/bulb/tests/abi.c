#include "bulb.h"
#include <assert.h>
#include <math.h>
#include <stdio.h>
int main(void){
 assert(bulb_abi_version()==1);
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
 assert(!bulb_destroy(b));puts("C ABI 1 OK");
}
