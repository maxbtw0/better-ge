import sys, pickle, collections
sys.path.insert(0, '.')
from i3dshapes import container, parse
a = pickle.load(open(sys.argv[1], "rb"))
b = container.load(sys.argv[2])
print("orig seed", a.seed, "saved seed", b.seed, "n", len(a.entities), len(b.entities))
ida = {parse.part_header(parse.R(e.data))[1]: e for e in a.entities}
same = diff = 0; ex = []
order_same = [parse.part_header(parse.R(e.data))[1] for e in a.entities] == [parse.part_header(parse.R(e.data))[1] for e in b.entities]
for e in b.entities:
    i = parse.part_header(parse.R(e.data))[1]
    if ida[i].data == e.data and ida[i].type == e.type: same += 1
    else:
        diff += 1
        if len(ex) < 5:
            sa, sb = parse.parse(ida[i]), parse.parse(e)
            ex.append((sa['name'], len(ida[i].data), len(e.data), [len(x['data']) for x in sa.get('attachments', [])], [len(x['data']) for x in sb.get('attachments', [])]))
print("order same:", order_same, "identical:", same, "different:", diff); [print(x) for x in ex]
