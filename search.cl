#ifdef NV_SHF
inline uint2 align_words(uint2 hi, uint2 lo, uint2 bits) {
    uint x,y;
    asm("shf.r.wrap.b32 %0, %1, %2, %3;" : "=r"(x) : "r"(lo.x),"r"(hi.x),"r"(bits.x));
    asm("shf.r.wrap.b32 %0, %1, %2, %3;" : "=r"(y) : "r"(lo.y),"r"(hi.y),"r"(bits.y));
    return (uint2)(x,y);
}
#define amd_bitalign align_words
#elif defined(USE_AMD)
#pragma OPENCL EXTENSION cl_amd_media_ops : enable
#else
// The two halves of each Keccak lane are stored low word first.
inline uint2 align_words(uint2 hi, uint2 lo, uint2 bits) {
    return (hi << ((uint2)(32) - bits)) | (lo >> bits);
}
#define amd_bitalign align_words
#endif
// PTX lookup table for a ^ (~b & c) on NVIDIA GPUs.
#ifdef NV_LOP
inline uint2 chi(uint2 a,uint2 b,uint2 c) {
 uint x,y;
 asm("lop3.b32 %0, %1, %2, %3, 0xd2;" : "=r"(x) : "r"(a.x),"r"(b.x),"r"(c.x));
 asm("lop3.b32 %0, %1, %2, %3, 0xd2;" : "=r"(y) : "r"(a.y),"r"(b.y),"r"(c.y));
 return (uint2)(x,y);
}
#else
#define chi(a,b,c) ((a)^(~(b)&(c)))
#endif
#ifdef NV_XOR
inline uint2 xor3(uint2 a,uint2 b,uint2 c) {
    uint x,y;
    asm("lop3.b32 %0, %1, %2, %3, 0x96;" : "=r"(x) : "r"(a.x),"r"(b.x),"r"(c.x));
    asm("lop3.b32 %0, %1, %2, %3, 0x96;" : "=r"(y) : "r"(a.y),"r"(b.y),"r"(c.y));
    return (uint2)(x,y);
}
#else
#define xor3(a,b,c) ((a)^(b)^(c))
#endif
#ifdef SPLIT_LAST
#define FULL_ROUNDS 23
#else
#define FULL_ROUNDS 24
#endif
__constant ulong rc[24]={0x1UL,0x8082UL,0x800000000000808aUL,0x8000000080008000UL,0x808bUL,0x80000001UL,0x8000000080008081UL,0x8000000000008009UL,0x8aUL,0x88UL,0x80008009UL,0x8000000aUL,0x8000808bUL,0x800000000000008bUL,0x8000000000008089UL,0x8000000000008003UL,0x8000000000008002UL,0x8000000000000080UL,0x800aUL,0x800000008000000aUL,0x8000000080008081UL,0x8000000000008080UL,0x80000001UL,0x8000000080008008UL};
static inline __attribute__((always_inline)) void first_row(__private uint2 *a, __private uint2 *b, __private uint2 *d) {
    uint2 c[5];
c[0]=xor3(xor3(a[0],a[5],a[10]),a[15],a[20]);
c[1]=xor3(xor3(a[1],a[6],a[11]),a[16],a[21]);
c[2]=xor3(xor3(a[2],a[7],a[12]),a[17],a[22]);
c[3]=xor3(xor3(a[3],a[8],a[13]),a[18],a[23]);
c[4]=xor3(xor3(a[4],a[9],a[14]),a[19],a[24]);
d[0]=c[4]^(amd_bitalign(as_uint2(c[1]),as_uint2(c[1]).yx,(uint2)(31)));
d[1]=c[0]^(amd_bitalign(as_uint2(c[2]),as_uint2(c[2]).yx,(uint2)(31)));
d[2]=c[1]^(amd_bitalign(as_uint2(c[3]),as_uint2(c[3]).yx,(uint2)(31)));
d[3]=c[2]^(amd_bitalign(as_uint2(c[4]),as_uint2(c[4]).yx,(uint2)(31)));
d[4]=c[3]^(amd_bitalign(as_uint2(c[0]),as_uint2(c[0]).yx,(uint2)(31)));
b[0]=(a[0]^d[0]);
b[1]=(amd_bitalign(as_uint2(a[6]^d[1]).yx,as_uint2(a[6]^d[1]).yx.yx,(uint2)(20)));
b[2]=(amd_bitalign(as_uint2(a[12]^d[2]).yx,as_uint2(a[12]^d[2]).yx.yx,(uint2)(21)));
b[3]=(amd_bitalign(as_uint2(a[18]^d[3]),as_uint2(a[18]^d[3]).yx,(uint2)(11)));
b[4]=(amd_bitalign(as_uint2(a[24]^d[4]),as_uint2(a[24]^d[4]).yx,(uint2)(18)));
}

__kernel void search(__constant ulong *p, ulong base, __global uint *hit,
                  __global ulong *digest, uint trace) {
    uint i=get_global_id(0);
    ulong n=base+i; uint2 a[25]={0}, b[25], d[5];
    for(int j=0;j<16;j++) a[j]=as_uint2(p[j]);
    a[15].y|=(uint)n<<24;
    a[16]=as_uint2((n>>8)|0x8600000000000000UL);
    #pragma unroll 24
    for(int r=0;r<FULL_ROUNDS;r++){
    first_row(a,b,d);
b[5]=(amd_bitalign(as_uint2(a[3]^d[3]),as_uint2(a[3]^d[3]).yx,(uint2)(4)));
b[6]=(amd_bitalign(as_uint2(a[9]^d[4]),as_uint2(a[9]^d[4]).yx,(uint2)(12)));
b[7]=(amd_bitalign(as_uint2(a[10]^d[0]),as_uint2(a[10]^d[0]).yx,(uint2)(29)));
b[8]=(amd_bitalign(as_uint2(a[16]^d[1]).yx,as_uint2(a[16]^d[1]).yx.yx,(uint2)(19)));
b[9]=(amd_bitalign(as_uint2(a[22]^d[2]).yx,as_uint2(a[22]^d[2]).yx.yx,(uint2)(3)));
b[10]=(amd_bitalign(as_uint2(a[1]^d[1]),as_uint2(a[1]^d[1]).yx,(uint2)(31)));
b[11]=(amd_bitalign(as_uint2(a[7]^d[2]),as_uint2(a[7]^d[2]).yx,(uint2)(26)));
b[12]=(amd_bitalign(as_uint2(a[13]^d[3]),as_uint2(a[13]^d[3]).yx,(uint2)(7)));
b[13]=(amd_bitalign(as_uint2(a[19]^d[4]),as_uint2(a[19]^d[4]).yx,(uint2)(24)));
b[14]=(amd_bitalign(as_uint2(a[20]^d[0]),as_uint2(a[20]^d[0]).yx,(uint2)(14)));
b[15]=(amd_bitalign(as_uint2(a[4]^d[4]),as_uint2(a[4]^d[4]).yx,(uint2)(5)));
b[16]=(amd_bitalign(as_uint2(a[5]^d[0]).yx,as_uint2(a[5]^d[0]).yx.yx,(uint2)(28)));
b[17]=(amd_bitalign(as_uint2(a[11]^d[1]),as_uint2(a[11]^d[1]).yx,(uint2)(22)));
b[18]=(amd_bitalign(as_uint2(a[17]^d[2]),as_uint2(a[17]^d[2]).yx,(uint2)(17)));
b[19]=(amd_bitalign(as_uint2(a[23]^d[3]).yx,as_uint2(a[23]^d[3]).yx.yx,(uint2)(8)));
b[20]=(amd_bitalign(as_uint2(a[2]^d[2]).yx,as_uint2(a[2]^d[2]).yx.yx,(uint2)(2)));
b[21]=(amd_bitalign(as_uint2(a[8]^d[3]).yx,as_uint2(a[8]^d[3]).yx.yx,(uint2)(9)));
b[22]=(amd_bitalign(as_uint2(a[14]^d[4]).yx,as_uint2(a[14]^d[4]).yx.yx,(uint2)(25)));
b[23]=(amd_bitalign(as_uint2(a[15]^d[0]).yx,as_uint2(a[15]^d[0]).yx.yx,(uint2)(23)));
b[24]=(amd_bitalign(as_uint2(a[21]^d[1]),as_uint2(a[21]^d[1]).yx,(uint2)(30)));
a[0]=chi(b[0],b[1],b[2]);
a[1]=chi(b[1],b[2],b[3]);
a[2]=chi(b[2],b[3],b[4]);
a[3]=chi(b[3],b[4],b[0]);
a[4]=chi(b[4],b[0],b[1]);
a[5]=chi(b[5],b[6],b[7]);
a[6]=chi(b[6],b[7],b[8]);
a[7]=chi(b[7],b[8],b[9]);
a[8]=chi(b[8],b[9],b[5]);
a[9]=chi(b[9],b[5],b[6]);
a[10]=chi(b[10],b[11],b[12]);
a[11]=chi(b[11],b[12],b[13]);
a[12]=chi(b[12],b[13],b[14]);
a[13]=chi(b[13],b[14],b[10]);
a[14]=chi(b[14],b[10],b[11]);
a[15]=chi(b[15],b[16],b[17]);
a[16]=chi(b[16],b[17],b[18]);
a[17]=chi(b[17],b[18],b[19]);
a[18]=chi(b[18],b[19],b[15]);
a[19]=chi(b[19],b[15],b[16]);
a[20]=chi(b[20],b[21],b[22]);
a[21]=chi(b[21],b[22],b[23]);
a[22]=chi(b[22],b[23],b[24]);
a[23]=chi(b[23],b[24],b[20]);
a[24]=chi(b[24],b[20],b[21]);
a[0]^=as_uint2(rc[r]);}
#ifdef SPLIT_LAST
    // Only the first four lanes contribute to SHA3-256 output.
    first_row(a,b,d);
    a[0]=chi(b[0],b[1],b[2]) ^ as_uint2(rc[23]);
    if (!trace && as_ulong(as_uchar8(a[0]).s76543210) > p[16]) return;
    a[1]=chi(b[1],b[2],b[3]);
    a[2]=chi(b[2],b[3],b[4]);
    a[3]=chi(b[3],b[4],b[0]);
#endif
    if(trace && i==0) for(int j=0;j<4;j++) digest[j]=as_ulong(a[j]);
    for(int j=0;j<4;j++){
        ulong v=as_ulong(as_uchar8(a[j]).s76543210);
        if(v>p[16+j])return;
        if(v<p[16+j])break;
    }
    #ifdef ALL_HITS
    uint idx=atomic_inc(hit);
    if(idx<128) hit[1+idx]=i;
#else
    atomic_min(hit,i);
#endif
    }