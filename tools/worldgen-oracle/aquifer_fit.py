#!/usr/bin/env python3
"""Checks our reading of the aquifer and ore vein rules against probe worlds (stages in
aquifer_stages.py). Runs in CI only, on golden files from an earlier run; reads no game code."""

import argparse
import glob
import gzip
import hashlib
import itertools
import json
import os
import zipfile

import numpy as np

import oracle

np.seterr(over='ignore')
U=np.uint64
M=(1<<64)-1
def rotl(x,k): return (x<<U(k))|(x>>U(64-k))
def u(a): return np.asarray(a).astype(np.int64).view(np.uint64) if np.asarray(a).dtype!=np.uint64 else np.asarray(a)
class Xo:
    def __init__(s,lo,hi): s.lo=np.array(lo,dtype=U); s.hi=np.array(hi,dtype=U)
    def long(s):
        l,h=s.lo,s.hi
        n=rotl(l+h,17)+l; h=h^l
        s.lo=rotl(l,49)^h^(h<<U(21)); s.hi=rotl(h,28); return n
    def int(s,n):
        n=U(n); r=(s.long()&U(0xffffffff))*n
        return (r>>U(32)).astype(np.int64)
    def double(s): return (s.long()>>U(11)).astype(np.float64)*1.1102230246251565e-16
    def float(s): return ((s.long()>>U(40)).astype(np.float32)*np.float32(5.9604645e-8)).astype(np.float32)
def world(seed):
    l=(seed&M)^0x6a09e667f3bcc909; h=(l+0x9e3779b97f4a7c15)&M
    def mix(v):
        v=((v^(v>>30))*0xbf58476d1ce4e5b9)&M; v=((v^(v>>27))*0x94d049bb133111eb)&M; return v^(v>>31)
    r=Xo([mix(l)],[mix(h)]); return int(r.long()[0]),int(r.long()[0])
def md(name):
    d=hashlib.md5(name.encode()).digest(); return int.from_bytes(d[:8],'big'),int.from_bytes(d[8:],'big')
def named(pos,name):
    a,b=md(name); return Xo([pos[0]^a],[pos[1]^b])
def fork(r): return int(r.long()[0]),int(r.long()[0])
def poshash(x,y,z):
    x=np.asarray(x,dtype=np.int64);y=np.asarray(y,dtype=np.int64);z=np.asarray(z,dtype=np.int64)
    a=(x*3129871); a=((a+2**31)&0xffffffff)-2**31
    h=a^(z*116129781)^y
    return (h*h*42317861+h*11)>>16
G=np.array([[1,1,0],[-1,1,0],[1,-1,0],[-1,-1,0],[1,0,1],[-1,0,1],[1,0,-1],[-1,0,-1],[0,1,1],[0,-1,1],[0,1,-1],[0,-1,-1],[1,1,0],[0,-1,1],[-1,1,0],[0,-1,-1]],dtype=float)
class Perlin:
    def __init__(s,r):
        s.o=[float(r.double()[0])*256 for _ in range(3)]
        lo,hi=int(r.lo[0]),int(r.hi[0]); p=list(range(256))
        def nl():
            nonlocal lo,hi
            t=(lo+hi)&M; n=((((t<<17)|(t>>47))&M)+lo)&M; h=hi^lo
            lo=(((lo<<49)|(lo>>15))&M)^h^((h<<21)&M); hi=((h<<28)|(h>>36))&M; return n
        for i in range(256):
            n=256-i; v=(nl()&0xffffffff)*n
            if (v&0xffffffff)<n:
                t=(2**32-n)%n
                while (v&0xffffffff)<t: v=(nl()&0xffffffff)*n
            j=(v>>32)+i; p[i],p[j]=p[j],p[i]
        s.p=np.array(p*2+p[:4],dtype=np.int64)
    def __call__(s,x,y,z):
        x=x+s.o[0];y=y+s.o[1];z=z+s.o[2]
        xf,yf,zf=np.floor(x),np.floor(y),np.floor(z)
        a,b,c=x-xf,y-yf,z-zf
        X,Y,Z=[v.astype(np.int64)&255 for v in (xf,yf,zf)]
        f=lambda t:t*t*t*(t*(t*6-15)+10)
        p=s.p
        def g(i,j,k):
            h=p[(p[(p[(X+i)&255]+Y+j)&255]+Z+k)&255]&15
            gg=G[h]; return gg[...,0]*(a-i)+gg[...,1]*(b-j)+gg[...,2]*(c-k)
        l=lambda t,p,q:p+t*(q-p)
        u_,v_,w_=f(a),f(b),f(c)
        return l(w_,l(v_,l(u_,g(0,0,0),g(1,0,0)),l(u_,g(0,1,0),g(1,1,0))),l(v_,l(u_,g(0,0,1),g(1,0,1)),l(u_,g(0,1,1),g(1,1,1))))
class Normal:
    def __init__(s,pos,name,js):
        r=named(pos,name); fo=js['firstOctave']; am=js['amplitudes']; s.st=[]
        for _ in range(2):
            f=fork(r); L=len(am); fr=2.0**fo; pe=2.0**(L-1)/(2.0**L-1); o=[]
            for i,A in enumerate(am):
                if A: o.append((Perlin(named(f,'octave_%d'%(fo+i))),A*pe,fr))
                fr*=2; pe*=.5
            s.st.append(o)
        nz=[i for i,A in enumerate(am) if A]; n=nz[-1]-nz[0]+1; s.amp=5*n/(3*(n+1))
    def __call__(s,x,y,z):
        x,y,z=[np.asarray(v,dtype=float) for v in np.broadcast_arrays(x,y,z)]
        t=0
        for o,F in zip(s.st,(1.0,337/331)):
            for P,A,fr in o: t=t+A*P(x*F*fr,y*F*fr,z*F*fr)
        return t*s.amp
JAR=None
def noise(pos,name):
    js={'firstOctave':0,'amplitudes':[1.0]} if name=='mako_probe' else json.loads(JAR.read('data/minecraft/worldgen/noise/%s.json'%name))
    return Normal(pos,'minecraft:'+name,js)
def javahash(t):
    try: return int(t)
    except ValueError:
        h=0
        for c in t: h=(h*31+ord(c))&0xffffffff
        return h-2**32 if h>=2**31 else h
class Gold:
    """One golden file as flat arrays: x, y, z, kind (0 empty, 1 stone, 2 water, 3 lava, 9 other)."""
    def __init__(s,d,seed,stage,ylo=-64,yhi=320,step=1):
        path=glob.glob(f'{d}/**/{seed}-{stage}.blocks.gz',recursive=True)[0]
        with gzip.open(path) as f:
            h=json.loads(f.readline()); b=np.frombuffer(f.read(),dtype=np.uint8)
        s.palette=h['palette']; s.chunks=h['chunks']; b=b.reshape(len(s.chunks),384,16,16)[:,ylo+64:yhi+64]
        kind=np.array([0 if p=='minecraft:air' else 1 if p=='minecraft:stone' else 2 if p=='minecraft:water[level=0]' else 3 if p=='minecraft:lava[level=0]' else 9 for p in s.palette])
        c=np.array(s.chunks); Y,Z,X=np.meshgrid(np.arange(ylo,yhi),np.arange(16),np.arange(16),indexing='ij')
        s.x=(c[:,0,None]*16+X.ravel()).ravel()[::step]; s.z=(c[:,1,None]*16+Z.ravel()).ravel()[::step]
        s.y=np.broadcast_to(Y.ravel(),(len(c),Y.size)).ravel()[::step]
        s.raw=b.reshape(-1)[::step]; s.kind=kind[s.raw]
        print(stage,seed,len(s.chunks),'chunks',{p[10:]:int((b==i).sum()) for i,p in enumerate(s.palette)},flush=True)
class Aq:
    def __init__(s,seed):
        s.pos=world(javahash(seed)); s.f=fork(named(s.pos,'minecraft:aquifer'))
    def centers(s,i,j,k):
        r=Xo(poshash(i,j,k).view(np.uint64)^U(s.f[0]),np.full(np.shape(i),s.f[1],dtype=U))
        return i*16+r.int(10),j*12+r.int(9),k*16+r.int(10)
    def nearest(s,x,y,z,n=4,rng=((-1,1),(-1,1),(-1,1))):
        c=(x//16,y//12,z//16); A=[]
        for d in itertools.product(*[range(a,b+1) for a,b in rng]):
            p=s.centers(c[0]+d[0],c[1]+d[1],c[2]+d[2])
            A.append(((p[0]-x)**2+(p[1]-y)**2+(p[2]-z)**2,*p))
        D=np.array([a[0] for a in A]); o=np.argsort(D,axis=0,kind='stable')[:n]
        t=lambda q:np.take_along_axis(np.array([a[q] for a in A]),o,0)
        return t(0),t(1),t(2),t(3)
def val(L1,L2,y):
    g=np.abs(L1-L2); df=y+.5-(L1+L2)/2; e=g/2-np.abs(df)
    v=np.where(df>0,np.where(e>0,e/1.5,e/2.5),np.where(e+3>0,(e+3)/3,(e+3)/10)); return np.where(g==0,0,v)

def levels(sp,px,py,pz):
    cy=py//40
    return cy*40+20+np.floor(sp(px//16,cy*0.7142857142857143,pz//16)*10/3)*3

def ties(d):
    """Which cells are searched, in which order, and who wins a tie (stage AQ_BARN)."""
    data=[]
    for seed in ('0','mako'):
        A=Aq(seed); g=Gold(d,seed,'AQ_BARN',-20,250,3); n=noise(A.pos,'mako_probe'); k=np.ones(len(g.x),bool)
        den=-1+1.5*n(g.x*.0371,g.y*.0371,g.z*.0371); k=(den<=0)&(g.kind!=9)
        X,y,Z,den=g.x[k],g.y[k],g.z[k],den[k]
        data.append((A,noise(A.pos,'aquifer_fluid_level_spread'),noise(A.pos,'aquifer_lava'),X,y,Z,den,g.kind[k]==1,noise(A.pos,'aquifer_barrier')(X,y*.5,Z)))
    def run(ax,ay,order,last,ylo=-1,yhi=1):
        wrong=0
        for A,sp,la,X,y,Z,den,st,b in data:
            rx=range(0,2) if ax is not None else range(-1,2); sx=ax or 0
            c=((X-sx)//16,(y+ay)//12,(Z-sx)//16); R={'x':rx,'y':range(ylo,yhi+1),'z':rx}; T=[]
            for o in itertools.product(*[R[q] for q in order]):
                o=dict(zip(order,o)); p=A.centers(c[0]+o['x'],c[1]+o['y'],c[2]+o['z'])
                T.append(((p[0]-X)**2+(p[1]-y)**2+(p[2]-Z)**2,*p))
            if last: T=T[::-1]
            D=np.array([t[0] for t in T]); o=np.argsort(D,axis=0,kind='stable')[:3]
            D,px,py,pz=[np.take_along_axis(np.array([t[q] for t in T]),o,0) for q in range(4)]
            L=levels(sp,px,py,pz); lava=((np.abs(la(px//64,(py//40)*1.0,pz//64))>.3)&(L<=-10)).any(0)
            def pr(i,j):
                v=val(L[i],L[j],y); return 2*np.where(L[i]==L[j],0,np.where((v<-2)|(v>2),v,v+b))
            sim=lambda i,j:1-(D[j]-D[i])/25
            s1,s2,s3=sim(0,1),sim(0,2),sim(1,2)
            t=np.where(s1>0,s1*np.maximum(pr(0,1),np.maximum(np.where(s2>0,s2*pr(0,2),0),np.where(s3>0,s3*pr(1,2),0))),0)
            wrong+=int((((den+t>0)!=st)&~lava).sum())
        return wrong
    for order in ('xyz','zyx','yxz','xzy','zxy','yzx'):
        for last in (0,1): print('full search',order,'last wins' if last else 'first wins',run(None,0,order,last),flush=True)
    best=min(((run(None,0,o,l),o,l) for o in ('xyz','zyx','yxz','xzy') for l in (0,1)))
    for ax in range(0,16): print('x shift',ax,run(ax,0,best[1],best[2]),flush=True)
    for ay in range(-6,7): print('y shift',ay,run(None,ay,best[1],best[2]),flush=True)

def clear(A,g,gap=30):
    """Blocks whose nearest centre is far closer than the second one, grouped by centre."""
    D,px,py,pz=A.nearest(g.x,g.y,g.z,2); k=(D[1]-D[0]>gap)&np.isin(g.kind,(0,2,3))
    K=np.stack([px[0][k],py[0][k],pz[0][k]],1); u_,inv=np.unique(K,axis=0,return_inverse=True)
    return u_,inv.ravel(),g.y[k],g.kind[k]

def surf(x,z,n): return 50+60*n(x*.0131,0.,z*.0131)

def states(A,g):
    """Per centre: a level range (above the highest fluid, up to the lowest air)."""
    c,inv,y,kind=clear(A,g); lo=np.full(len(c),-999.); hi=np.full(len(c),999.)
    f=kind>=2; np.maximum.at(lo,inv[f],y[f]+1); np.minimum.at(hi,inv[~f],y[~f])
    return c,lo,hi

def grid(d):
    for seed in ('0','mako'):
        A=Aq(seed); g=Gold(d,seed,'AQ_GRID',-54,63); n=noise(A.pos,'mako_probe'); D,px,py,pz=A.nearest(g.x,g.y,g.z,2)
        v=n(px[0]*.713,py[0]*.713,pz[0]*.713)*100
        L=np.where(py[0]<-54,-54,np.where(v>.8,63,np.where(v>.4,py[0]//40*40+20,-999)))
        bad=((g.y<L)!=(g.kind==2))&(D[0]!=D[1]); print(seed,'wrong',bad.sum(),'of',len(bad))
        for i in np.nonzero(bad)[0][:12]: print('  ',g.x[i],g.y[i],g.z[i],g.palette[g.raw[i]],round(v[i],3),D[:,i],py[:,i])
        for t in (-57,-56,-55,-54,-53,-52):
            q=(py[0]==t)&(v>.8)&(D[1]-D[0]>20); print('  centre y',t,'water',(g.kind[q]==2).sum(),'air',(g.kind[q]==0).sum())

def surface(d):
    """AQ_SURF: which preliminary surface samples raise a centre to sea level."""
    rows=[]
    for seed in ('0','mako'):
        A=Aq(seed); g=Gold(d,seed,'AQ_SURF',-54,150); n=noise(A.pos,'mako_probe'); c,lo,hi=states(A,g)
        v=np.clip(1.5*n(c[:,0]*.0713,c[:,1]*.0713,c[:,2]*.0713),-1,1)
        o={(i,j):surf(c[:,0]+16*i,c[:,2]+16*j,n) for i in range(-4,5) for j in range(-3,4)}
        rows.append((c,lo,hi,v,o))
    c,lo,hi,v=[np.concatenate([r[k] for r in rows]) for k in range(4)]; o={k:np.concatenate([r[4][k] for r in rows]) for k in rows[0][4]}
    sea=(lo<=63)&(hi>=63)&(lo>-999); empty=(lo==-999)&(hi<999); y=c[:,1]; S=o[0,0]
    use=(y>-54)&(y<62); print('centres',use.sum(),'sea',(sea&use).sum(),'empty',(empty&use).sum(),'other',(use&~sea&~empty).sum())
    for i in np.nonzero(use&~sea&~empty)[0][:10]: print('  other',c[i],lo[i],hi[i],round(v[i],2),round(S[i],1))
    print('y - own surface, for v<0.4: flooded vs empty')
    for t in range(-40,41,4):
        q=use&(v<-.95)&(y-S>=t)&(y-S<t+4); print('  ',t,'sea',(q&sea).sum(),'empty',(q&empty).sum())
    base=use&(v<.35)&(v>-1.01)&(y-S<-14)
    print('below own surface: sea',(base&sea).sum(),'empty',(base&empty).sum())
    for j in range(-3,4): print('  '+' '.join('%5.1f/%5.1f'%(np.median(o[i,j][base&sea]),np.median(o[i,j][base&empty])) for i in range(-4,5)))
    P=np.stack([o[k] for k in sorted(o)],1); keys=sorted(o); print('own surface above sea+8, own y far below, still sea:')
    q=base&sea&(S>75)
    for i in np.nonzero(q)[0][:15]: print('  ',c[i],'v',round(v[i],2),'S',round(S[i],1),{k:round(float(P[i,a]),1) for a,k in enumerate(keys) if P[i,a]<64 and abs(k[0])<4})
    need=np.array([[ (P[np.ix_(q,[a])]<63).mean()] for a in range(len(keys))]).ravel() if q.any() else []
    print('share of samples under sea:',{k:round(float(a),2) for k,a in zip(keys,need)})
    np.savez_compressed('surface.npz',c=c,lo=lo,hi=hi,v=v,P=P,keys=np.array(keys))

def dark(d):
    for seed in ('0','mako'):
        A=Aq(seed); g=Gold(d,seed,'AQ_DARK',-54,63); n=noise(A.pos,'mako_probe'); c,lo,hi=states(A,g)
        e=-.2+n(c[:,0]*.031,c[:,1]*.031,c[:,2]*.031); p=.9+n(c[:,0]*.047,c[:,1]*.047,c[:,2]*.047)
        u_=c[:,1]>=-54; empty=(lo==-999)&(hi<999)&u_; sea=(lo>0)&u_
        print(seed,'empty',empty.sum(),'sea',sea.sum())
        for te in (-.25,-.23,-.225,-.22,-.21,-.2):
            for tp in (.85,.89,.9,.91,.95): print('  erosion <',te,'depth >',tp,'wrong',(((e<te)&(p>tp))!=empty)[empty|sea].sum())

def main():
    global JAR
    ap=argparse.ArgumentParser(); ap.add_argument('--work',required=True); ap.add_argument('--golden',required=True); ap.add_argument('--checks',nargs='+',default=['ties'])
    a=ap.parse_args(); JAR=zipfile.ZipFile(oracle.fetch_jars('1.21.11',a.work)[1])
    for c in a.checks: print('==',c,flush=True); globals()[c](a.golden)

if __name__=='__main__': main()
