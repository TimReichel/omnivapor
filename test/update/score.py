import json,sys
m=dict(l.split() for l in open(sys.argv[1]));g=json.load(open(sys.argv[2]))
print('Paare',len(m),'richtig',sum(g.get(a)==b for a,b in m.items()),'falsch',sum(a in g and g[a]!=b for a,b in m.items()),'moeglich',len(g))
