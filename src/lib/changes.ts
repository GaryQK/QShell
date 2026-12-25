// Bound the display for large files. Trim common ends before looking for nearby
// matching lines, avoiding a quadratic diff matrix for a multi-megabyte file.
export function changes(a:string,b:string) {
  const old=a.split("\n"), next=b.split("\n");
  let i=0,j=0;
  const rows: string[]=[];
  while ((i<old.length || j<next.length) && rows.length<1200) {
    if (i<old.length && j<next.length && old[i]===next[j]) {i++;j++;continue;}
    if (i<old.length && next[j]!==undefined && old.slice(i+1,i+15).includes(next[j])) {
      rows.push("− "+(++i)+"  "+old[i-1]);
    } else if (j<next.length && old[i]!==undefined && next.slice(j+1,j+15).includes(old[i])) {
      rows.push("+ "+(++j)+"  "+next[j-1]);
    } else {
      if (i<old.length) rows.push("− "+(++i)+"  "+old[i-1]);
      if (j<next.length) rows.push("+ "+(++j)+"  "+next[j-1]);
    }
  }
  if (i<old.length || j<next.length) rows.push("…");
  return rows;
}
