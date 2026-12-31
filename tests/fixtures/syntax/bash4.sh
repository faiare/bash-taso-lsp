#!/bin/bash
case $1 in
  a*) echo a ;;&
  *b) echo b ;&
  c) echo c ;;
esac
coproc worker { cat; }
echo all &>> log
echo both |& cat
echo {01..10..2}
