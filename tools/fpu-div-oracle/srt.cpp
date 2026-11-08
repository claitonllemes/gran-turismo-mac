#include <cstdio>
#include <cstdint>
#include <vector>
#include <algorithm>
using namespace std;
struct P{int64_t ma,mb,v,q;int big;};
vector<P> D;
static inline int64_t sx(int64_t x,int bits){ x&=((int64_t)1<<bits)-1; return (x^((int64_t)1<<(bits-1)))-((int64_t)1<<(bits-1)); }
int W=30;
int run(int N,int t,int A,int B,int mode,bool force1,int64_t*out){
  int64_t m=((int64_t)1<<W)-1;
  int hit=0;
  for(size_t i=0;i<D.size();i++){
    const P&p=D[i];
    int64_t S=p.ma,C=0,d=2*p.mb,Q=0;
    for(int j=1;j<=N;j++){
      int64_t est;
      if(mode==0) est=sx(S>>t,W-t)+sx(C>>t,W-t);
      else est=sx((S+C)>>t,W-t);
      if(mode==0) est=sx(est,W-t+1);
      int q= est>=A?1:(est<B?-1:0);
      if(j==1&&force1)q=1;
      Q=Q*2+q;
      int64_t x=(2*S)&m,y=(2*C)&m,z=0; int64_t cin=0;
      if(q==1){z=(~d)&m;cin=1;} else if(q==-1){z=d&m;}
      y|=cin;
      int64_t s=x^y^z,c=(((x&y)|(x&z)|(y&z))<<1)&m;
      S=s;C=c;
    }
    int bl=64-__builtin_clzll(Q>0?Q:1);
    int sh=bl-24;
    int64_t V= sh>=0? (Q>>sh):(Q<<(-sh));
    if(V==p.v)hit++;
  }
  return hit;
}
int main(){
  FILE*f=fopen("pairs.txt","r"); P p;
  while(fscanf(f,"%ld %ld %ld %ld %d",&p.ma,&p.mb,&p.v,&p.q,&p.big)==5)D.push_back(p);
  printf("%zu pairs\n",D.size());
  int best=0;
  for(int N=24;N<=27;N++)for(int mode=0;mode<2;mode++)for(int fo=0;fo<2;fo++)for(int t=14;t<=26;t++)for(int A=-8;A<=8;A++)for(int B=-12;B<=A;B++){
    int h=run(N,t,A,B,mode,fo,0);
    if(h>best-3){ if(h>best)best=h; printf("N=%d mode=%d f1=%d t=%d A=%d B=%d hit=%d (%.2f%%)\n",N,mode,fo,t,A,B,h,100.0*h/D.size()); fflush(stdout);}
  }
  printf("best %d\n",best);
}
