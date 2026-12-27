import json,sys
m=dict(l.split() for l in open(sys.argv[1]));g=json.load(open(sys.argv[2]))
print('pairs',len(m),'right',sum(g.get(a)==b for a,b in m.items()),'wrong',sum(a in g and g[a]!=b for a,b in m.items()),'possible',len(g))
