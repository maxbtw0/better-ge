"""Vergleicht die GE-Vertices der Spline-Oberflächen (getShapeVertexPositions) mit Kurvenhypothesen."""
import numpy as np, re
D='tests/T27_probe/'
s=open(D+'T27_probe.i3d',encoding='latin-1').read()
def cvs(name):
    m=re.search(rf'<NurbSurface name="{name}geo"[^>]*numU="(\d+)" numV="(\d+)">(.*?)</NurbSurface>',s,re.S)
    return np.array([[float(c) for c in p.split()] for p in re.findall(r'<cv p="([^"]+)"',m[3])]).reshape(int(m[2]),int(m[1]),3)
def mirror(n):
    A=[]
    for k in range(16*n+1):
        t=k/(16*n)*(n-1); i=min(int(t),n-2); u=t-i
        w=np.zeros(n+2); w[i:i+4]=np.array([(1-u)**3,3*u**3-6*u*u+4,-3*u**3+3*u*u+3*u+1,u**3])/6
        r=w[1:-1].copy(); r[0]+=2*w[0]; r[1]-=w[0]; r[-1]+=2*w[-1]; r[-2]-=w[-1]; A.append(r)
    return np.array(A)
def clamped(n,p):
    p=min(p,n-1); kn=np.r_[[0]*p,np.linspace(0,1,n-p+1),[1]*p]
    def N(i,d,t):
        if d==0: return float(kn[i]<=t<kn[i+1] or (t==1 and kn[i+1]==1 and kn[i]<1))
        a=0 if kn[i+d]==kn[i] else (t-kn[i])/(kn[i+d]-kn[i])*N(i,d-1,t)
        b=0 if kn[i+d+1]==kn[i+1] else (kn[i+d+1]-t)/(kn[i+d+1]-kn[i+1])*N(i+1,d-1,t)
        return a+b
    return np.array([[N(i,p,k/(16*n)) for i in range(n)] for k in range(16*n+1)])
if __name__=='__main__':
    for n in ['S1_f5','C31','C41','C51','C52','C62']:
        V=np.loadtxt(D+f'out/v_{n}.txt'); V=V.reshape(-1,3); P=cvs('S1' if n[0]=='S' else n); nv,nu=P.shape[:2]
        print(n,V.shape,'erwartet',(16*nu+1)*(16*nv+1),'max y',V[:,1].max().round(3))
        for name,f in [('mirror',mirror),('clamped3',lambda k:clamped(k,3)),('clamped2',lambda k:clamped(k,2))]:
            G=np.einsum('vj,ui,jik->vuk',f(nv),f(nu),P)
            for o,g in [('vu',G),('uv',G.transpose(1,0,2))]:
                g=g.reshape(-1,3)
                if len(g)==len(V): print('  ',name,o,np.abs(g-V).max().round(5))
    print(np.loadtxt(D+'out/v_M_33s.txt').reshape(-1,3)[[0,1,2,32,33,34,-2,-1]])
    print(np.loadtxt(D+'out/v_S1_f5.txt').reshape(-1,3)[:6])
    print('--- Bézier vom Grad n-1, 16·n Schritte')
    from math import comb
    bez=lambda n:np.array([[comb(n-1,i)*(k/(16*n))**i*(1-k/(16*n))**(n-1-i) for i in range(n)] for k in range(16*n+1)])
    for n in ['S1_f5','C31','C41','C51','C52','C62']:
        V=np.loadtxt(D+f'out/v_{n}.txt').reshape(-1,3); P=cvs('S1' if n[0]=='S' else n); nv,nu=P.shape[:2]
        G=np.einsum('vj,ui,jik->vuk',bez(nv),bez(nu),P).reshape(-1,3)
        d=np.sqrt(((V[:,None]-G[None])**2).sum(2)); print(n,'GE zu wir',d.min(1).max().round(5),'wir zu GE',d.min(0).max().round(5))
    print('--- Schritte vertauscht: u bekommt 16·numV, v 16·numU')
    b2=lambda n,s:np.array([[comb(n-1,i)*(k/s)**i*(1-k/s)**(n-1-i) for i in range(n)] for k in range(s+1)])
    for n in ['S1_f5','C31','C41','C51','C52','C62']:
        V=np.loadtxt(D+f'out/v_{n}.txt').reshape(-1,3); P=cvs('S1' if n[0]=='S' else n); nv,nu=P.shape[:2]
        G=np.einsum('vj,ui,jik->vuk',b2(nv,16*nu),b2(nu,16*nv),P).reshape(-1,3)
        d=np.sqrt(((V[:,None]-G[None])**2).sum(2)); print(n,'GE zu wir',d.min(1).max().round(5),'wir zu GE',d.min(0).max().round(5))
