import numpy as np, sys, os
np.set_printoptions(linewidth=230, precision=2, suppress=True)
D='tests/T27_probe/out/' if os.path.isdir('tests') else 'out/'
L=lambda n:(np.loadtxt(D+n+'_0.txt'),np.loadtxt(D+n+'_1.txt'))
if __name__=='__main__':
    for n in ['M_9','M_33','M_33s','M_33r','M_min','M_max','M_fall','M_fallE','M_noise','M_smooth','S1_f0','S1_f1','S1_f5']:
        a,b=L(n); d=np.abs(b-a)>.004; z,x=np.where(d)
        print(n,'geändert',d.sum(), 'x',x.min()-30 if len(x) else '',x.max()-30 if len(x) else '','z',z.min()-30 if len(z) else '',z.max()-30 if len(z) else '', 'base',a[30:60,30:60].min(),a[30:60,30:60].max(), 'neu',b[d].min() if d.any() else '',b[d].max() if d.any() else '')
