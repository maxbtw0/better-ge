import sys, pickle, collections
sys.path.insert(0, '.')
from i3dshapes import container, parse
a = pickle.load(open(sys.argv[1], "rb")); b = container.load(sys.argv[2])
ida = {parse.part_header(parse.R(e.data))[1]: e for e in a.entities}
stat = collections.Counter(); ex = []
for e in b.entities:
    sa = parse.parse(ida[parse.part_header(parse.R(e.data))[1]]); sb = parse.parse(e)
    if ida[sb['id']].data == e.data: continue
    if sa['kind'] != 'shape': stat['nonshape:' + sa['kind']] += 1; continue
    mesh_same = ida[sb['id']].data[:sa['attach_offset']] == e.data[:sb['attach_offset']]
    stat['mesh_same' if mesh_same else 'mesh_diff'] += 1
    for x, y in zip(sa['attachments'], sb['attachments']):
        if x['data'] != y['data']:
            d = [i for i in range(min(len(x['data']), len(y['data']))) if x['data'][i] != y['data'][i]]
            stat[('att_diff', x['flags'])] += 1
            if len(ex) < 6: ex.append((sa['name'], x['flags'], len(x['data']), len(d), d[:12], x['data'][d[0]-4:d[0]+12].hex(), y['data'][d[0]-4:d[0]+12].hex()))
print(dict(stat)); [print(z) for z in ex]
