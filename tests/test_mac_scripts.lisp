;;; SPDX-License-Identifier: GPL-3.0-or-later
;;; Copyright (C) 2026 hrmcngs

;;; Run with: sbcl --script tests/test_mac_scripts.lisp
;;; Exercise mac/update.sh routing with fake tools; never touch the installed
;;; input method. The installer itself (former install.sh / install-app.sh /
;;; start-input-method.sh) is Rust now and covered by the unit tests in
;;; rust/mac-register/src/install.rs; mac/build-cli.sh routing is covered by
;;; rust/cli/examples/mac-build-cli.rs tests.
(require :asdf)

(defparameter *root*
  (uiop:pathname-parent-directory-pathname
   (uiop:pathname-directory-pathname *load-truename*)))

(defun write-file (path text)
  (ensure-directories-exist path)
  (with-open-file (stream path :direction :output :if-exists :supersede)
    (write-string text stream)))

(defun fake-tool (work name body)
  (let ((path (merge-pathnames name work)))
    (write-file path (format nil "#!/bin/bash~%~A~%" body))
    (uiop:run-program (list "chmod" "+x" (namestring path)))))

(defun run-script (work name argument)
  (uiop:run-program
   (append (list "env"
                 (concatenate 'string "PATH=" (namestring work) ":" (uiop:getenv "PATH"))
                 (concatenate 'string "MELTYPE_TEST_LOG="
                              (namestring (merge-pathnames "calls" work)))
                 "bash" (namestring (merge-pathnames name work)))
           (if (listp argument) argument (list argument)))
   :output *standard-output* :error-output *error-output*))

(defun call-with-work-directory (test)
  (let ((work (uiop:ensure-directory-pathname
               (string-trim '(#\Newline #\Return)
                            (uiop:run-program
                             '("mktemp" "-d" "/tmp/meltype-lisp-tests.XXXXXX")
                             :output :string)))))
    (unwind-protect (funcall test work)
      (uiop:delete-directory-tree work :validate t))))

(defun test-update (work)
  (let* ((source (uiop:read-file-string (merge-pathnames "mac/update.sh" *root*)))
         (original "$HOME/Library/Input Methods/Meltype.app")
         (position (search original source))
         (app (namestring (merge-pathnames "Meltype.app" work))))
    (assert position)
    (write-file (merge-pathnames "update.sh" work)
                (concatenate 'string (subseq source 0 position) app
                             (subseq source (+ position (length original))))))
  (fake-tool work "Meltype.app/Contents/MacOS/Meltype"
             "echo \"app:$*\" >> \"$MELTYPE_TEST_LOG\"")
  (fake-tool work "Meltype.app/Contents/MacOS/MeltypeRegisterInputSource"
             "echo \"start:$*\" >> \"$MELTYPE_TEST_LOG\"")
  (fake-tool work "cargo"
             "echo \"build:$MELTYPE_SKIP_START:$*\" >> \"$MELTYPE_TEST_LOG\"")
  (fake-tool work "uname" "echo Darwin")
  (fake-tool work "swift" "echo select >> \"$MELTYPE_TEST_LOG\"")
  (fake-tool work "open" "echo UNEXPECTED_OPEN >> \"$MELTYPE_TEST_LOG\"; exit 1")
  (run-script work "update.sh" nil)
  (let ((lines (uiop:read-file-lines (merge-pathnames "calls" work)))
        (app (namestring (merge-pathnames "Meltype.app" work))))
    (assert (uiop:string-prefix-p "build:1:run --locked --manifest-path " (first lines)))
    (assert (search "-p meltype-cli --example mac-build-cli -- --test --install"
                    (first lines)))
    (assert (uiop:string-prefix-p "app:--check-inputs " (second lines)))
    (dolist (expected (list (concatenate 'string "start:--start-input-method " app)
                            "app:--register-input-source" "select"))
      (assert (member expected lines :test #'equal)))
    (assert (not (member "UNEXPECTED_OPEN" lines :test #'equal)))))

(defun test-update-failure-recovery (work)
  (test-update work)
  (dolist (failure '("build" "check"))
    (write-file (merge-pathnames "calls" work) "")
    (fake-tool work "cargo" (if (equal failure "build") "exit 23" "exit 0"))
    (fake-tool work "Meltype.app/Contents/MacOS/Meltype"
               (if (equal failure "check")
                   (format nil "if [[ \"$1\" == --check-inputs ]]; then exit 23; fi~%echo \"app:$*\" >> \"$MELTYPE_TEST_LOG\"")
                   "echo \"app:$*\" >> \"$MELTYPE_TEST_LOG\""))
    (let ((status nil))
      (handler-case (run-script work "update.sh" nil)
        (uiop:subprocess-error (condition)
          (setf status (uiop:subprocess-error-code condition))))
      (assert (eql 23 status)))
    (let ((lines (uiop:read-file-lines (merge-pathnames "calls" work)))
          (app (namestring (merge-pathnames "Meltype.app" work))))
      (dolist (expected (list (concatenate 'string "start:--start-input-method " app)
                              "app:--register-input-source" "select"))
        (assert (member expected lines :test #'equal))))))

(defun test-failed-start-does-not-select (work)
  (test-update work)
  (write-file (merge-pathnames "calls" work) "")
  (fake-tool work "Meltype.app/Contents/MacOS/MeltypeRegisterInputSource" "exit 1")
  (let ((failed nil))
    (handler-case (run-script work "update.sh" nil)
      (uiop:subprocess-error () (setf failed t)))
    (assert failed))
  (let ((lines (uiop:read-file-lines (merge-pathnames "calls" work))))
    (assert (not (member "select" lines :test #'equal)))
    (assert (not (member "app:--register-input-source" lines :test #'equal)))))

(handler-case
    (progn
      (call-with-work-directory #'test-update)
      (format t "PASS update routing~%")
      (call-with-work-directory #'test-failed-start-does-not-select)
      (format t "PASS failed startup keeps input source~%")
      (call-with-work-directory #'test-update-failure-recovery)
      (format t "PASS update failure recovery~%3/3 passed~%"))
  (error (condition)
    (format *error-output* "FAIL: ~A~%" condition)
    (uiop:quit 1)))
