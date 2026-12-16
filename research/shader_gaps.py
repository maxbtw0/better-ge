"""Bedarf der Basegame-Shader gegenüber der allgemeinen GSL-Übersetzung (docs/plans/shader-uebersetzer.md).

Textanalyse über alle Varianten mit und ohne Alpha-Blending (GEOMETRY_TYPE = normales Mesh): welche Sprachmittel,
Einfügepunkte, Engine-Funktionen, -Variablen und Texturtypen der erreichbare Code verlangt und in welcher Etappe ein
Shader damit vollständig wäre. Schätzung zur Planung; was wirklich übersetzt, misst der Test `coverage_report`
(cargo test --release -p render coverage_report -- --ignored --nocapture).

Aufruf im Repo-Wurzelordner: python research/shader_gaps.py
"""
import re,glob,os,collections,subprocess,sys
import xml.etree.ElementTree as ET
D="C:/Program Files (x86)/Steam/steamapps/common/Farming Simulator 25/data/shaders/"
rd=lambda f:open(D+os.path.basename(f),encoding='utf-8-sig',errors='replace').read()
strip=lambda c:re.sub(r'//[^\n]*','',re.sub(r'/\*.*?\*/','',c,flags=re.S))
CONST={'GPU_PROFILE':2,'GPU_PROFILE_LOW':0,'GPU_PROFILE_MEDIUM':1,'GPU_PROFILE_HIGH':2,'GPU_PROFILE_VERY_HIGH':3,
 'GEOMETRY_TYPE':0,'GEOMETRY_FOLIAGE':1,'GEOMETRY_TERRAIN':2,'GEOMETRY_FILL_PLANE':3,'GEOMETRY_PARTICLE_SYSTEM':4,'GEOMETRY_TYRE_TRACK':5}
ID=re.compile(r'[A-Za-z_]\w*')
class Pre:
    def __init__(s,defs): s.d=dict.fromkeys(defs,'');s.fm=set();s.eng=set()
    def cond(s,e):
        e=re.sub(r'defined\s*\(?\s*(\w+)\s*\)?',lambda m:' 1 ' if m[1] in s.d else ' 0 ',e)
        e=ID.sub(lambda m:str(CONST.get(m[0], s.d.get(m[0]) or 0)),e).replace('&&',' and ').replace('||',' or ')
        e=re.sub(r'!(?!=)',' not ',e)
        return bool(eval(e))
    def run(s,t):
        out=[];st=[]
        for l in strip(t).replace('\\\n',' ').splitlines():
            a=not st or st[-1][0]; m=re.match(r'\s*#\s*(\w+)\s*(.*)',l)
            if not m:
                if a:
                    for _ in range(4): l=ID.sub(lambda m:s.d.get(m[0]) or m[0],l)
                    out.append(l)
                continue
            k,r=m[1],m[2].strip()
            if k in('if','ifdef','ifndef'):
                c=a and (r in s.d if k=='ifdef' else r not in s.d if k=='ifndef' else s.cond(r)); st.append([c,c,a])
            elif k=='elif': c=(not st[-1][1]) and st[-1][2] and s.cond(r); st[-1][0]=c; st[-1][1]|=c
            elif k=='else': st[-1][0]=st[-1][2] and not st[-1][1]; st[-1][1]=True
            elif k=='endif': st.pop()
            elif not a: pass
            elif k=='define':
                m=re.match(r'(\w+)(.*)',r); s.d[m[1]]=m[2].strip() if not m[2].startswith('(') else ''
                if m[2].startswith('('): s.fm.add(m[1])
            elif k=='undef': s.d.pop(r.split()[0],None)
            elif k=='include':
                if '<' in r: s.eng.add(r)
                else: out.append(s.run(rd(r.strip('" '))))
        return '\n'.join(out)
TY=r'(?:void|bool|int|uint|float|half)(?:\d(?:x\d)?)?'
INTR=set("abs min max clamp sign floor ceil round trunc sqrt exp exp2 log log2 sin cos tan asin acos atan sinh cosh tanh saturate normalize radians degrees pow step smoothstep atan2 reflect fwidth ldexp frac rsqrt ddx ddy fmod lerp dot cross length distance transpose determinant any all mul sincos if for while return switch defined".split())
HAVE=set("tex2DSample tex2DSampleLod tex2DFetch tex2DSize getDefaultTexCoords convertDefaultTexCoords getBitangentSide getNormal getTangent getBitangent getPosition getUnnormalizedTangentSpaceNormal getTangentSpaceNormal".split())
src=open('crates/render/src/gslc/mod.rs',encoding='utf8').read()
lst=lambda n:re.findall(r'"(\w+)"',src[src.index('const '+n):src.index('];',src.index('const '+n))])
SUP=lst('SUPPORTED');IGN=set(lst('IGNORED'))
def funcs(t):
    f={}
    for m in re.finditer(r'\b([A-Za-z_]\w*)\s*&?\s+([A-Za-z_]\w*)\s*\(([^(){};]*)\)\s*\{',t):
        if m[1] in('else','return'): continue
        i=m.end();d=1
        while i<len(t) and d: d+={'{':1,'}':-1}.get(t[i],0); i+=1
        f.setdefault(m[2],[]).append((m[1],m[3],t[m.end():i]))
    return f
GL="cShared0 cShared1 cShared2 cShared3 cShared4 cShared5 cWetness invViewMatrix viewMatrix projMatrix invProjMatrix viewProjMatrix viewportSize lodViewpoint cameraPositionInAbsoluteWorldspace facing viewDir worldPosition worldNormal worldTangent worldBitangent prevWorldPosition ssao oColor lighting lightColor lightAtten wetness porosity wetShininess refractionMap envMap sceneDepthMap reflectionMap tangentSpaceNormal alphaValue distanceBlendAlpha refractingLightingScale specularColor projPosition viewPosition tangentSpaceViewDir parallaxHeight decalTerrainDetailOverlayFakeY diffuseLighting specularLighting forceMask autoclear envMapDiffuseColor envMapSpecularColor worldToTangentSpaceMat".split()
res={}
for p in sorted(glob.glob(D+'*.xml')):
    n=os.path.basename(p)[:-4]; r=ET.fromstring(rd(p)); L=r.find('.//LodLevel')
    G={g.get('name'):g.get('define') for g in r.findall('.//Groups/Group')}
    tex={t.get('name'):(t.get('type') or '2d') for t in r.findall('.//Textures/Texture')}
    inj=[(c.get('position'),c.text or '') for c in L.findall('.//CodeInjection')]
    inj.sort(key=lambda x:0 if x[0]=='SHARED_START' else 1 if x[0]=='CONFIG_DEFINES' else 2)
    params={x.get('name') for x in r.findall('.//Parameters/Parameter')}
    gaps=collections.defaultdict(set)
    for v in [None]+r.findall('.//Variations/Variation'):
      for al in (0,1):
        d=['ALBEDO_MAP','NORMAL_MAP','GLOSS_MAP','SPECULAR','LIGHTING','DIFFUSE','FLIP_TEXCOORD_Y']+(['ALPHA_BLENDED'] if al else [])
        for g in ((v.get('groups') or '').split() if v is not None else []):
            if G.get(g): d.append(G[g])
        pre=Pre(d)
        if v is not None and v.text: pre.run(v.text)
        code=collections.defaultdict(str)
        for pos,t in inj: code[pos]+=pre.run(t)+'\n'
        if pre.eng: gaps['lang'].add('Engine-Include '+str(pre.eng))
        if pre.fm: gaps['lang'].add('funcmacro')
        alltext='\n'.join(code.values()); F=funcs(alltext)
        roots=''
        for pos,t in code.items():
            if not t.strip() or pos in IGN: continue
            if pos not in SUP or pos=='FINAL_POS_FS': gaps['pos'].add(pos)
            if not pos.startswith('LIB_FUNCTION') and pos not in('SHARED_START','CONFIG_DEFINES'): roots+=t+'\n'
        seen=set();todo=[roots];reach=''
        while todo:
            t=todo.pop();reach+=t+'\n'
            for c in set(re.findall(r'\b([A-Za-z_]\w*)\s*\(',t)):
                if c in F:
                    if c not in seen:
                        seen.add(c)
                        for ret,a,b in F[c]:
                            todo.append(b)
                            if re.search(r'\b(out|inout)\s',a): gaps['lang'].add('out/inout')
                            if 'texture' in a or 'ampler' in a: gaps['lang'].add('Textur-Parameter')
                            if 'uffer' in a: gaps['lang'].add('Buffer-Parameter')
                            if not re.match(TY+'$',ret): gaps['lang'].add('struct')
                elif c in('clip',): gaps['lang'].add('clip/discard')
                elif c not in INTR and c not in HAVE and not re.match(TY+'$',c): gaps['fn'].add(c)
        if 'discard' in reach: gaps['lang'].add('clip/discard')
        if re.search(r'float4x3|float3x4',reach): gaps['lang'].add('float4x3')
        w=set(re.findall(r'(?<![.\w])([A-Za-z_]\w*)',reach))
        decl=set(re.findall(TY+r'\s+([A-Za-z_]\w*)',reach))
        for g in GL:
            if g in w and g not in decl: gaps['var'].add(g)
        for t in w&set(tex):
            if tex[t].lower() not in('2d',): gaps['tex'].add(tex[t])
        for a,b in re.findall(r'\b(In|instance|In\.vs)\.(\w+)',reach):
            if b in('frontFacing','screenPos','screenPosW','screenPosZ','position') and a=='In.vs' or b=='frontFacing': gaps['fld'].add(f'{a}.{b}')
            if a=='instance' and b not in('modelMatrix','prevModelMatrix'): gaps['fld'].add('instance.'+b)
            if b in('blendWeights','blendIndices'): gaps['fld'].add('skinning')
    res[n]=gaps
for kind in('lang','pos','fn','var','fld','tex'):
    c=collections.defaultdict(list)
    for n,g in res.items():
        for x in g[kind]: c[x].append(n)
    print('##',kind)
    for k,v in sorted(c.items(),key=lambda x:-len(x[1])): print(len(v),k,v if len(v)<4 else '')

use={}
usage=subprocess.run([sys.executable,'research/shader_usage.py'],capture_output=True).stdout.decode('latin-1')
for l in usage.splitlines():
    f=l.split('\t')
    if len(f)>6 and f[0].endswith('.xml'): use[f[0][:-4]]=int(f[6])
g={n:{k:sorted(v) for k,v in x.items()} for n,x in res.items()}
print('## Etappen (Shader, Materialien)')
S={}
def put(s,xs):
    for x in xs.split(): S[x]=s
put(3,"convertDepthToEyeZ getLinearSceneDepth sampleSceneRawDepthMap sceneDepthMap refractionMap GET_REFRACTION_COLOR_TEX_FS GET_REFRACTION_COLOR_FS refractingLightingScale GET_REFLECTION_COLOR_FS getReflectionColorTex invProjMatrix cameraPositionInAbsoluteWorldspace autoclear distanceBlendAlpha")
put(2,"getRainOcclusionFactor getHeightAboveTerrain getTerrainDiffuse getTerrainRoughness getTerrainWorldspaceNormal getTerrainPorosity")
put(4,"2dArray buffer 2d_uint cube bufferFetch texCubeSample clusterLightsBuffer")
OUT="terrainShader tireTrackShader precipitationShader skyShader groundHeightShader psSubUVShader psColorShader psMeshShader fillPlaneShader".split()
st={}
for n,k in g.items():
    if n in OUT: st[n]=5;continue
    xs=[x for v in k.values() for x in v]
    if n in('vehicleShader','placeableShader'): xs=[x for x in xs if x!='2dArray']
    st[n]=max([S.get(x,1) for x in xs] or [0])
tot=sum(use.values()); c=0;cs=0
for s in range(6):
    ns=[n for n in st if st[n]==s]; m=sum(use.get(n,0) for n in ns); c+=m;cs+=len(ns)
    print(s,len(ns),m,'cum',cs,c,f'{100*c/tot:.1f}% ohne Vehicle {100*(c-use["vehicleShader"])/(tot-use["vehicleShader"]):.1f}%' ); print('   ',sorted(ns,key=lambda n:-use.get(n,0)))
print(tot,len(use))
